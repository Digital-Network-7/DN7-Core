//! Pure checks for one session intention. The service looks up the record by
//! account, login context and idempotency key. It serializes all changes with
//! ticket digest replacement, permission checks and lease creation.
//!
//! This module stores neither ticket secrets nor an account database.

use dn7_types::{RelayId, RequestId, SequenceNumber, SessionId, SessionLeaseId};
use thiserror::Error;

use super::{
    Correlated,
    control::{Accepted, Progress, Redeem},
    http::CreateSession,
    session::{ServerSession, SessionState, SessionTimeout, StateError},
    terminal::Attach,
};

/// An operation failed without acquiring any additional rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ExchangeError {
    /// A retry changed the original request.
    #[error("conflicting session intent")]
    Conflict,
    /// A stale generation, a consumed ticket or an incorrect binding.
    #[error("unavailable session grant")]
    Unavailable,
    /// A response did not match the outstanding exchange.
    #[error("unmatched control response")]
    Unmatched,
    /// The requested operation cannot advance the state.
    #[error(transparent)]
    State(#[from] StateError),
}

/// Server-side model of an issued session. Use a separate instance per
/// authenticated operation key. The first ticket has generation one.
#[derive(Debug)]
pub struct Issuance {
    original: CreateSession,
    session: SessionId,
    relay: RelayId,
    generation: SequenceNumber,
    lease: Option<SessionLeaseId>,
    machine: ServerSession,
}

impl Issuance {
    /// Record a new assignment after the application has authorized it.
    pub fn new(original: CreateSession, session: SessionId, relay: RelayId) -> Self {
        Self {
            original,
            session,
            relay,
            generation: SequenceNumber::new(1),
            lease: None,
            machine: ServerSession::default(),
        }
    }

    /// Inspect a retry using the original operation key without returning any secret.
    pub fn status(
        &self,
        request: &CreateSession,
    ) -> Result<(SessionId, SessionState, SequenceNumber), ExchangeError> {
        if *request != self.original {
            return Err(ExchangeError::Conflict);
        }
        Ok((self.session, self.machine.state(), self.generation))
    }

    /// Replace a still-unconsumed ticket after a lost issuance reply. The caller
    /// must atomically replace the stored digest and recheck the assignment.
    pub fn replace_ticket(
        &mut self,
        request: &CreateSession,
        expected: SequenceNumber,
    ) -> Result<SequenceNumber, ExchangeError> {
        let (_, state, current) = self.status(request)?;
        if state != SessionState::Issued || expected != current {
            return Err(ExchangeError::Unavailable);
        }
        let next = current
            .get()
            .checked_add(1)
            .ok_or(ExchangeError::Unavailable)?;
        self.generation = SequenceNumber::new(next);
        Ok(self.generation)
    }

    /// Consume a ticket after the service verifies the digest, expiry, Relay
    /// instance, access rights and target configuration. The generation comes
    /// from the verified record, never from the terminal client.
    pub fn redeem(
        &mut self,
        request: &Redeem,
        verified_generation: SequenceNumber,
        authenticated_relay: RelayId,
        lease: SessionLeaseId,
    ) -> Result<(), ExchangeError> {
        if self.session != request.session_id
            || self.relay != authenticated_relay
            || self.generation != verified_generation
            || self.lease.is_some()
        {
            return Err(ExchangeError::Unavailable);
        }
        self.machine.redeem()?;
        self.lease = Some(lease);
        Ok(())
    }

    /// Accept progress only from the assigned Relay for this specific grant.
    pub fn report(&mut self, relay: RelayId, report: &Progress) -> Result<(), ExchangeError> {
        if self.relay != relay
            || report.session_id != self.session
            || Some(report.session_lease_id) != self.lease
        {
            return Err(ExchangeError::Unavailable);
        }
        self.machine.progress(report.seq, report.state)?;
        Ok(())
    }

    /// Cancel this intent. Late replies cannot reopen the session.
    pub fn cancel(&mut self) {
        self.machine.cancel();
    }

    /// Apply a local deadline without a Relay report. Under the same lock,
    /// recheck the current ticket generation or lease deadline before calling.
    pub fn timeout(&mut self, reason: SessionTimeout) {
        self.machine.timeout(reason);
    }

    /// Claim cleanup once for this intent. Commit the claim and any durable
    /// cleanup work in the same transaction as the terminal state.
    #[must_use]
    pub fn take_cleanup(&mut self) -> bool {
        self.machine.take_cleanup()
    }

    /// Expose state for status queries and renewal checks without bypassing bindings.
    pub fn session(&self) -> &ServerSession {
        &self.machine
    }
}

/// Correlates the two independent request IDs without keeping the ticket.
#[derive(Debug)]
pub struct PendingGrant {
    client_id: RequestId,
    control_id: RequestId,
    session: SessionId,
}

impl PendingGrant {
    /// Move the client's ticket to the authenticated control link.
    pub fn begin(
        attach: Correlated<Attach>,
        control_id: RequestId,
    ) -> Result<(Self, Correlated<Redeem>), ExchangeError> {
        if attach.request_id == control_id {
            return Err(ExchangeError::Conflict);
        }
        let Attach { session_id, ticket } = attach.payload;
        Ok((
            Self {
                client_id: attach.request_id,
                control_id,
                session: session_id,
            },
            Correlated {
                request_id: control_id,
                payload: Redeem { session_id, ticket },
            },
        ))
    }

    /// Consume the pending request exactly once. The returned ID belongs to the
    /// original attach, for use after the Server has acknowledged PTY readiness.
    pub fn accept(self, response: &Correlated<Accepted>) -> Result<RequestId, ExchangeError> {
        if self.control_id != response.request_id || self.session != response.payload.session_id {
            return Err(ExchangeError::Unmatched);
        }
        Ok(self.client_id)
    }
}
