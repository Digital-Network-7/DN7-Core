//! Relay-side authorization for one session on one live connection.
//!
//! Pass readings from a single monotonic clock, measured from the same origin.
//! The application schedules timers and stops forwarding on expiry or revocation.
//! Never restore a lease from a previous process.

use std::{num::NonZeroU32, time::Duration};

use dn7_types::{RequestId, SequenceNumber, SessionId, SessionLeaseId};
use thiserror::Error;

use super::control::{Renew, Renewed, Revoked};

/// Reasons a lease check or control event can fail.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum LeaseError {
    /// The current deadline or the returned TTL has already elapsed.
    #[error("session lease expired")]
    Expired,
    /// The server revoked this session lease.
    #[error("session lease revoked")]
    Revoked,
    /// A clock reading preceded an earlier reading for this lease.
    #[error("monotonic lease clock moved backwards")]
    ClockRegression,
    /// The local clock cannot represent the authorization deadline.
    #[error("session lease deadline overflow")]
    DeadlineOverflow,
    /// The event belongs to a different session or lease.
    #[error("session lease mismatch")]
    WrongLease,
    /// The latest request ID was reused or the response has no matching request.
    #[error("unexpected lease renewal")]
    UnexpectedRenewal,
    /// All renewal sequence numbers have been used.
    #[error("lease renewal sequence exhausted")]
    SequenceExhausted,
}

#[derive(Debug)]
struct Renewal {
    request_id: RequestId,
    seq: SequenceNumber,
    // A completed request retains its identity but cannot be accepted again.
    sent_at: Option<Duration>,
}

/// Local authorization established by a matched `grant.accepted` response.
///
/// Check this lease before forwarding, even while a renewal is in flight.
/// Expiry, revocation and clock errors permanently disable this instance.
#[derive(Debug)]
pub struct RelayLease {
    session_id: SessionId,
    session_lease_id: SessionLeaseId,
    deadline: Result<Duration, LeaseError>,
    last_observed: Duration,
    latest: Option<Renewal>,
}

impl RelayLease {
    /// Start a lease after authenticating and correlating the grant response.
    /// `sent_at` is the time the relay sent `grant.redeem`, and `now` is the
    /// time it processes the response. The request's transit time counts.
    pub fn new(
        session_id: SessionId,
        session_lease_id: SessionLeaseId,
        lease_ttl_ms: NonZeroU32,
        sent_at: Duration,
        now: Duration,
    ) -> Result<Self, LeaseError> {
        let mut lease = Self {
            session_id,
            session_lease_id,
            deadline: deadline(sent_at, lease_ttl_ms),
            last_observed: sent_at,
            latest: None,
        };
        lease.check(now)?;
        Ok(lease)
    }

    /// Require a live lease. The deadline itself is already too late.
    pub fn check(&mut self, now: Duration) -> Result<(), LeaseError> {
        let deadline = self.deadline?;
        if now < self.last_observed {
            self.deadline = Err(LeaseError::ClockRegression);
        } else if now >= deadline {
            self.deadline = Err(LeaseError::Expired);
        }
        self.last_observed = now;
        self.deadline.map(|_| ())
    }

    /// Allocate the next sequence number starting at one. Supply a fresh
    /// envelope ID and send time. This supersedes any unanswered request
    /// without extending the current authorization.
    pub fn begin_renewal(
        &mut self,
        request_id: RequestId,
        sent_at: Duration,
    ) -> Result<Renew, LeaseError> {
        self.check(sent_at)?;
        let next = match &self.latest {
            None => 1,
            Some(last) if last.request_id == request_id => {
                return Err(LeaseError::UnexpectedRenewal);
            }
            Some(last) => last
                .seq
                .get()
                .checked_add(1)
                .ok_or(LeaseError::SequenceExhausted)?,
        };
        let renew_seq = SequenceNumber::new(next);
        self.latest = Some(Renewal {
            request_id,
            seq: renew_seq,
            sent_at: Some(sent_at),
        });
        Ok(Renew {
            session_id: self.session_id,
            session_lease_id: self.session_lease_id,
            renew_seq,
        })
    }

    /// Accept the latest pending renewal exactly once. The request ID,
    /// sequence and both session identifiers must match. The response must
    /// arrive before both the old and new deadlines.
    pub fn accept_renewal(
        &mut self,
        request_id: RequestId,
        response: &Renewed,
        now: Duration,
    ) -> Result<(), LeaseError> {
        self.check(now)?;
        self.check_ids(response.session_id, response.session_lease_id)?;
        let sent_at = self
            .latest
            .as_mut()
            .filter(|last| last.request_id == request_id && last.seq == response.renew_seq)
            .and_then(|last| last.sent_at.take())
            .ok_or(LeaseError::UnexpectedRenewal)?;
        self.deadline = deadline(sent_at, response.lease_ttl_ms);
        self.check(now)
    }

    /// Discard a pending request after a timeout or error. A late response
    /// cannot extend the lease. Fatal errors still require connection cleanup.
    pub fn discard_renewal(&mut self, request_id: RequestId) -> Result<(), LeaseError> {
        self.deadline?;
        self.latest
            .as_mut()
            .filter(|last| last.request_id == request_id)
            .and_then(|last| last.sent_at.take())
            .ok_or(LeaseError::UnexpectedRenewal)?;
        Ok(())
    }

    /// Immediately stop this lease on a matching revocation. Repeats are harmless.
    pub fn revoke(&mut self, event: &Revoked) -> Result<(), LeaseError> {
        self.check_ids(event.session_id, event.session_lease_id)?;
        if self.deadline.is_ok() {
            self.deadline = Err(LeaseError::Revoked);
        }
        Ok(())
    }

    pub(super) fn check_ids(
        &self,
        session_id: SessionId,
        lease_id: SessionLeaseId,
    ) -> Result<(), LeaseError> {
        if self.session_id != session_id || self.session_lease_id != lease_id {
            return Err(LeaseError::WrongLease);
        }
        Ok(())
    }
}

fn deadline(sent_at: Duration, ttl_ms: NonZeroU32) -> Result<Duration, LeaseError> {
    sent_at
        .checked_add(Duration::from_millis(u64::from(ttl_ms.get())))
        .ok_or(LeaseError::DeadlineOverflow)
}
