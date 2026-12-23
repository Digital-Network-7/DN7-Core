//! Serial state changes for one server session and one relay connection.
//!
//! The caller binds events to the authenticated session, lease and request,
//! checks deadlines and serializes changes to each instance.

use std::{fmt, time::Duration};

use dn7_types::{RequestId, SequenceNumber};
use serde::{Deserialize, Deserializer, Serialize, de};
use thiserror::Error;

use super::{
    Correlated,
    control::{Accepted, Progress, ServerMessage},
    flow::{Flow, FlowError},
    lease::{LeaseError, RelayLease},
    terminal::ClientMessage,
};

/// Server view of a terminal session.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// A ticket is available for redemption.
    #[default]
    Issued,
    /// Redemption succeeded on one connection.
    Attaching,
    /// The relay is setting up the target and PTY.
    Connecting,
    /// The server has accepted the relay's ready report.
    Ready,
    /// Normal shutdown has begun.
    Closing,
    /// Normal shutdown finished.
    Closed,
    /// Establishment or forwarding ended in failure.
    Failed,
}

impl<'de> Deserialize<'de> for SessionState {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Derived enum decoding would also accept {"ready":null}.
        struct StateVisitor;

        impl de::Visitor<'_> for StateVisitor {
            type Value = SessionState;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a session state string")
            }

            fn visit_str<E: de::Error>(self, name: &str) -> Result<Self::Value, E> {
                match name {
                    "issued" => Ok(SessionState::Issued),
                    "attaching" => Ok(SessionState::Attaching),
                    "connecting" => Ok(SessionState::Connecting),
                    "ready" => Ok(SessionState::Ready),
                    "closing" => Ok(SessionState::Closing),
                    "closed" => Ok(SessionState::Closed),
                    "failed" => Ok(SessionState::Failed),
                    _ => Err(E::custom("unknown session state")),
                }
            }
        }

        deserializer.deserialize_str(StateVisitor)
    }
}

/// A rejected change leaves the server session unchanged.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum StateError {
    /// The session is no longer available for redemption.
    #[error("session unavailable for redemption")]
    GrantUnavailable,
    /// The event is out of order for this session or connection.
    #[error("invalid session transition")]
    InvalidTransition,
    /// A report is stale or changes the meaning of a sequence number.
    #[error("invalid progress sequence")]
    InvalidSequence,
    /// The Server denied setup or did not echo the exact connecting report.
    #[error("unconfirmed connecting report")]
    Unconfirmed,
    /// The connection's lease could not authorize this setup step.
    #[error(transparent)]
    Lease(#[from] LeaseError),
}

/// A local Server deadline, independent of Relay progress messages.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionTimeout {
    /// The unconsumed ticket expired.
    Ticket,
    /// The total setup deadline elapsed before readiness.
    Establishment,
    /// The current authorization expired without renewal.
    Lease,
    /// Normal shutdown did not complete in time.
    Cleanup,
}

/// Server state for one issued ticket. Mutate under the same lock or
/// transaction that checks the ticket and its bindings.
#[derive(Debug, Default)]
pub struct ServerSession {
    state: SessionState,
    last_progress: Option<(SequenceNumber, SessionState)>,
    cancelled: bool,
    timeout_reason: Option<SessionTimeout>,
    cleanup_taken: bool,
}

impl ServerSession {
    /// Current authoritative state.
    pub fn state(&self) -> SessionState {
        self.state
    }

    /// Whether cancellation ended establishment before the session was ready.
    pub fn was_cancelled(&self) -> bool {
        self.cancelled
    }

    /// Whether the state permits a renewal, subject to authorization checks.
    pub fn can_renew(&self) -> bool {
        use SessionState::*;
        matches!(self.state, Attaching | Connecting | Ready)
    }

    /// Commit an externally validated grant. A retry cannot succeed twice.
    pub fn redeem(&mut self) -> Result<(), StateError> {
        if self.state != SessionState::Issued {
            return Err(StateError::GrantUnavailable);
        }
        self.state = SessionState::Attaching;
        Ok(())
    }

    /// Apply an authenticated progress report. Exact retries are harmless.
    pub fn progress(&mut self, seq: SequenceNumber, next: SessionState) -> Result<(), StateError> {
        use SessionState::*;
        if self.state == Issued || matches!(next, Issued | Attaching) {
            return Err(StateError::InvalidTransition);
        }
        if self
            .last_progress
            .is_some_and(|(last, reported)| seq < last || (seq == last && next != reported))
        {
            return Err(StateError::InvalidSequence);
        }
        if next != self.state {
            match (self.state, next) {
                (Attaching, Connecting) | (Connecting, Ready) | (Ready, Closing) => {
                    self.state = next
                }
                (_, Closed) => self.close()?,
                (_, Failed) => self.fail()?,
                _ => return Err(StateError::InvalidTransition),
            }
        }
        self.last_progress = Some((seq, next));
        Ok(())
    }

    /// Cancel establishment or initiate normal shutdown if ready won the race.
    pub fn cancel(&mut self) {
        use SessionState::*;
        match self.state {
            Issued | Attaching | Connecting => {
                self.cancelled = true;
                self.state = Failed;
            }
            Ready => self.state = Closing,
            Closing | Closed | Failed => {}
        }
    }

    /// Apply a deadline verified by the caller. Ignore deadlines for earlier
    /// phases and preserve the first terminal outcome, including its cause.
    pub fn timeout(&mut self, reason: SessionTimeout) {
        use SessionState::*;
        self.state = match (self.state, reason) {
            (Issued, SessionTimeout::Ticket)
            | (Attaching | Connecting, SessionTimeout::Establishment)
            | (Attaching | Connecting | Ready, SessionTimeout::Lease) => Failed,
            (Closing, SessionTimeout::Cleanup | SessionTimeout::Lease) => Closed,
            _ => return,
        };
        self.timeout_reason = Some(reason);
    }

    /// Which local deadline ended the session, if any.
    pub fn timeout_reason(&self) -> Option<SessionTimeout> {
        self.timeout_reason
    }

    /// Claim Server cleanup once, whether a report or a local event ended the session.
    #[must_use]
    pub fn take_cleanup(&mut self) -> bool {
        if self.cleanup_taken || !matches!(self.state, SessionState::Closed | SessionState::Failed)
        {
            return false;
        }
        self.cleanup_taken = true;
        true
    }

    /// Fail an active session. Cleanup errors cannot change a normal shutdown.
    pub fn fail(&mut self) -> Result<(), StateError> {
        use SessionState::*;
        if matches!(self.state, Closing | Closed) {
            return Err(StateError::InvalidTransition);
        }
        self.state = Failed;
        Ok(())
    }

    /// Finish normal shutdown, including after a cleanup timeout.
    pub fn close(&mut self) -> Result<(), StateError> {
        use SessionState::*;
        if !matches!(self.state, Closing | Closed) {
            return Err(StateError::InvalidTransition);
        }
        self.state = Closed;
        Ok(())
    }
}

/// Local phase of one relay connection.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RelayState {
    /// The first message must attach the session.
    #[default]
    AwaitingAttach,
    /// Waiting for a positive redemption response.
    AwaitingGrant,
    /// A grant arrived. Do not contact the target before the Server confirms.
    AwaitingConnectingAck,
    /// The Server confirmed setup. Verify the host and authenticate.
    Connecting,
    /// The application has permission to start one PTY request.
    OpeningPty,
    /// Waiting for server confirmation and delivery of the ready message.
    AwaitingReady,
    /// Binary messages are allowed in both directions.
    Forwarding,
    /// Forwarding has stopped and resources must be released.
    CleanupPending,
    /// The owner has claimed cleanup for this connection.
    CleanupTaken,
}

/// A single relay connection, including its bounded terminal flow.
#[derive(Debug, Default)]
pub struct RelaySession {
    state: RelayState,
    // Keep the session and lease binding until the PTY request starts.
    connecting: Option<Correlated<Progress>>,
    pub(super) flow: Flow,
}

impl RelaySession {
    #[cfg(test)]
    pub(super) fn forwarding_for_test() -> Self {
        Self {
            state: RelayState::Forwarding,
            ..Self::default()
        }
    }

    /// Current relay phase.
    pub fn state(&self) -> RelayState {
        self.state
    }

    fn advance(&mut self, from: RelayState, to: RelayState) -> Result<(), StateError> {
        if self.state != from {
            return Err(StateError::InvalidTransition);
        }
        self.state = to;
        Ok(())
    }

    /// Apply the timing rules for one decoded terminal control message.
    /// The owner performs any external work only on success. This method
    /// already applies attach, close and acknowledgment effects.
    pub fn on_client(&mut self, message: &ClientMessage) -> Result<(), FlowError> {
        match message {
            ClientMessage::Attach(_) => self.attach().map_err(|_| FlowError::InvalidState),
            ClientMessage::Ack(ack) => self.acknowledge(ack.consumed_bytes),
            ClientMessage::Resize(_) if self.state == RelayState::Forwarding => Ok(()),
            ClientMessage::Close(_) if self.state != RelayState::AwaitingAttach => {
                self.stop();
                Ok(())
            }
            _ => {
                self.stop();
                Err(FlowError::InvalidState)
            }
        }
    }

    /// Accept the first attach. A second attach terminates the connection.
    pub fn attach(&mut self) -> Result<(), StateError> {
        self.advance(RelayState::AwaitingAttach, RelayState::AwaitingGrant)
            .inspect_err(|_| self.stop())
    }

    /// After matching the grant, send the returned report with a fresh ID.
    /// The grant alone does not permit contacting the target.
    pub fn accepted(
        &mut self,
        grant: &Accepted,
        request_id: RequestId,
    ) -> Result<Correlated<Progress>, StateError> {
        self.advance(RelayState::AwaitingGrant, RelayState::AwaitingConnectingAck)?;
        let report = Correlated {
            request_id,
            payload: Progress {
                session_id: grant.session_id,
                session_lease_id: grant.session_lease_id,
                state: SessionState::Connecting,
                seq: SequenceNumber::new(1),
            },
        };
        self.connecting = Some(report);
        Ok(report)
    }

    fn check_setup_lease(
        &mut self,
        lease: &mut RelayLease,
        now: Duration,
    ) -> Result<(), StateError> {
        let binding = self
            .connecting
            .ok_or(StateError::InvalidTransition)?
            .payload;
        lease
            .check_ids(binding.session_id, binding.session_lease_id)
            .and_then(|()| lease.check(now))
            .inspect_err(|_| self.stop())?;
        Ok(())
    }

    /// Pass the authenticated reply routed to this request. A denial, mismatch
    /// or invalid lease ends setup. Only success permits the first target I/O.
    /// Call [Self::stop] on timeout, decode failure or control disconnect.
    pub fn confirm_connecting(
        &mut self,
        reply: &ServerMessage,
        lease: &mut RelayLease,
        now: Duration,
    ) -> Result<(), StateError> {
        if self.state != RelayState::AwaitingConnectingAck {
            return Err(StateError::InvalidTransition);
        }
        if !matches!(reply, ServerMessage::Progressed(ack) if self.connecting.as_ref() == Some(ack))
        {
            self.stop();
            return Err(StateError::Unconfirmed);
        }
        self.check_setup_lease(lease, now)?;
        self.state = RelayState::Connecting;
        Ok(())
    }

    /// After host verification and authentication, call immediately before
    /// requesting the PTY. Start the request exactly once on success.
    pub fn begin_pty(&mut self, lease: &mut RelayLease, now: Duration) -> Result<(), StateError> {
        if self.state != RelayState::Connecting {
            return Err(StateError::InvalidTransition);
        }
        self.check_setup_lease(lease, now)?;
        self.connecting = None;
        self.state = RelayState::OpeningPty;
        Ok(())
    }

    /// The PTY is ready for the relay to report progress to the server.
    pub fn pty_ready(&mut self) -> Result<(), StateError> {
        self.advance(RelayState::OpeningPty, RelayState::AwaitingReady)
    }

    /// The server confirmed readiness and the relay sent the client its ready message.
    pub fn ready_sent(&mut self) -> Result<(), StateError> {
        self.advance(RelayState::AwaitingReady, RelayState::Forwarding)
    }

    /// Stop before processing late callbacks, even if output is blocked.
    pub fn stop(&mut self) {
        self.connecting = None;
        if self.state != RelayState::CleanupTaken {
            self.state = RelayState::CleanupPending;
            self.flow.discard_queued();
        }
    }

    /// Revoke authorization immediately, independently of output credit.
    pub fn revoke(&mut self) {
        self.stop();
    }

    /// Return true only to the first cleanup attempt after a stop.
    #[must_use]
    pub fn take_cleanup(&mut self) -> bool {
        self.advance(RelayState::CleanupPending, RelayState::CleanupTaken)
            .is_ok()
    }
}
