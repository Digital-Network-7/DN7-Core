//! The issuer and Relay each use their own monotonic time domain.
use super::{Grant, Lease, Renew, Renewed};
use dn7_types::{RequestId, SequenceNumber};
use std::{num::NonZeroU32, time::Duration};
use thiserror::Error;

/// A local deadline or correlation rule rejected a renewal.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub enum LeaseError {
    /// Expired, revoked, arithmetic overflow or a non-monotonic local instant.
    #[error("inactive transfer lease")]
    Inactive,
    /// Wrong task, lease, sequence or current request.
    #[error("unmatched renewal")]
    Unmatched,
}

fn deadline(at: Duration, ttl: NonZeroU32) -> Result<Duration, LeaseError> {
    at.checked_add(Duration::from_millis(ttl.get().into()))
        .ok_or(LeaseError::Inactive)
}
#[derive(Debug)]
struct Window {
    ids: Lease,
    expires: Duration,
    observed: Duration,
    sequence: u64,
    stopped: bool,
}
impl Window {
    fn new(g: &Grant, base: Duration, now: Duration) -> Result<Self, LeaseError> {
        let mut w = Self {
            ids: Lease {
                transfer_id: g.transfer_id,
                lease_id: g.lease_id,
            },
            expires: deadline(base, g.lease_ttl_ms)?,
            observed: base,
            sequence: 0,
            stopped: false,
        };
        w.check(now)?;
        Ok(w)
    }
    fn check(&mut self, now: Duration) -> Result<(), LeaseError> {
        if self.stopped || now < self.observed || now >= self.expires {
            self.stopped = true;
            return Err(LeaseError::Inactive);
        }
        self.observed = now;
        Ok(())
    }
    fn next(&self) -> Result<Renew, LeaseError> {
        Ok(Renew {
            transfer_id: self.ids.transfer_id,
            lease_id: self.ids.lease_id,
            renewal_sequence: SequenceNumber::new(
                self.sequence.checked_add(1).ok_or(LeaseError::Inactive)?,
            ),
        })
    }
}

/// Authority side of one live task. Drop on generation change. Check access,
/// task phase and budgets in the same transaction before calling [Self::renew].
#[derive(Debug)]
pub struct AuthorityLease {
    window: Window,
    request: Option<RequestId>,
}
impl AuthorityLease {
    /// Create at the local instant the single-use grant is redeemed.
    pub fn new(grant: &Grant, now: Duration) -> Result<Self, LeaseError> {
        Ok(Self {
            window: Window::new(grant, now, now)?,
            request: None,
        })
    }
    /// New requests advance exactly once. An identical retry returns only the
    /// remaining duration of that decision, rounded down to milliseconds.
    pub fn renew(
        &mut self,
        id: RequestId,
        request: Renew,
        now: Duration,
        ttl: NonZeroU32,
    ) -> Result<Renewed, LeaseError> {
        self.window.check(now)?;
        let w = &mut self.window;
        if request.transfer_id != w.ids.transfer_id || request.lease_id != w.ids.lease_id {
            return Err(LeaseError::Unmatched);
        }
        let duration = if self.request == Some(id) && request.renewal_sequence.get() == w.sequence {
            let left = (w.expires - now).as_millis();
            u32::try_from(left)
                .ok()
                .and_then(NonZeroU32::new)
                .ok_or(LeaseError::Inactive)?
        } else {
            if self.request == Some(id) || request != w.next()? {
                return Err(LeaseError::Unmatched);
            }
            w.expires = deadline(now, ttl)?;
            w.sequence = request.renewal_sequence.get();
            self.request = Some(id);
            ttl
        };
        Ok(Renewed {
            transfer_id: w.ids.transfer_id,
            lease_id: w.ids.lease_id,
            renewal_sequence: request.renewal_sequence,
            lease_ttl_ms: duration,
        })
    }
    /// Verify the authority is still valid when processing other operations.
    pub fn check(&mut self, now: Duration) -> Result<(), LeaseError> {
        self.window.check(now)
    }
    /// Invalidate this authority once. No later renewal can revive it.
    pub fn stop(&mut self) {
        self.window.stopped = true;
    }
    /// Local absolute deadline, for scheduling a sweep.
    pub fn expires(&self) -> Duration {
        self.window.expires
    }
}

/// Relay-side deadline measured from the original send. The connection owner
/// must discard this object on disconnect, budget loss or cancellation.
#[derive(Debug)]
pub struct RelayLease {
    window: Window,
    pending: Option<(RequestId, Duration)>,
    last: Option<RequestId>,
}
impl RelayLease {
    /// Grant arrival time cannot move the initial expiry forward.
    pub fn new(grant: &Grant, sent: Duration, now: Duration) -> Result<Self, LeaseError> {
        Ok(Self {
            window: Window::new(grant, sent, now)?,
            pending: None,
            last: None,
        })
    }
    /// Check immediately before any content I/O, publication or cleanup.
    pub fn check(&mut self, now: Duration) -> Result<(), LeaseError> {
        self.window.check(now)
    }
    /// Start one request. Retrying it keeps the original send time.
    pub fn begin(&mut self, id: RequestId, now: Duration) -> Result<Renew, LeaseError> {
        self.check(now)?;
        if self.last == Some(id) || self.pending.is_some_and(|(current, _)| id != current) {
            return Err(LeaseError::Unmatched);
        }
        let request = self.window.next()?;
        self.pending.get_or_insert((id, now));
        Ok(request)
    }
    /// Accept exactly the outstanding response before the previous deadline.
    pub fn accept(
        &mut self,
        id: RequestId,
        reply: Renewed,
        now: Duration,
    ) -> Result<(), LeaseError> {
        self.check(now)?;
        let (expected, sent) = self.pending.ok_or(LeaseError::Unmatched)?;
        let renewal = self.window.next()?;
        if expected != id
            || renewal.transfer_id != reply.transfer_id
            || renewal.lease_id != reply.lease_id
            || renewal.renewal_sequence != reply.renewal_sequence
        {
            return Err(LeaseError::Unmatched);
        }
        let expires = deadline(sent, reply.lease_ttl_ms)?;
        self.pending = None;
        self.last = Some(id);
        self.window.expires = expires;
        self.window.sequence = reply.renewal_sequence.get();
        self.check(now)
    }
    /// Stop further work, including a pending renewal.
    pub fn stop(&mut self) {
        self.pending = None;
        self.window.stopped = true;
    }
    /// Revoke only a matching task and lease on this generation.
    pub fn revoke(&mut self, ids: Lease) -> bool {
        if self.window.ids != ids {
            return false;
        }
        self.stop();
        true
    }
    /// Local deadline for the highest-priority cancellation timer.
    pub fn expires(&self) -> Duration {
        self.window.expires
    }
}
