//! Serial state changes for one server session and one relay connection.
//!
//! The caller binds events to the authenticated session, lease and request,
//! checks deadlines and serializes changes to each instance.

use std::fmt;

use dn7_types::SequenceNumber;
use serde::{Deserialize, Deserializer, Serialize, de};
use thiserror::Error;

use super::{
    flow::{Flow, FlowError},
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
    /// Establishing the target connection and PTY.
    Connecting,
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
    pub(super) flow: Flow,
}

impl RelaySession {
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

    /// Start connecting only on an explicit, matching grant acceptance.
    pub fn accepted(&mut self) -> Result<(), StateError> {
        self.advance(RelayState::AwaitingGrant, RelayState::Connecting)
    }

    /// The PTY is ready for the relay to report progress to the server.
    pub fn pty_ready(&mut self) -> Result<(), StateError> {
        self.advance(RelayState::Connecting, RelayState::AwaitingReady)
    }

    /// The server confirmed readiness and the relay sent the client its ready message.
    pub fn ready_sent(&mut self) -> Result<(), StateError> {
        self.advance(RelayState::AwaitingReady, RelayState::Forwarding)
    }

    /// Stop before processing late callbacks, even if output is blocked.
    pub fn stop(&mut self) {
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
