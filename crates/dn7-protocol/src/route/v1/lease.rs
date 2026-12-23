//! Independent, monotonic lifetime checks. The caller authenticates peers,
//! compares credentials and persists changes before acknowledging them.
use super::{LEASE_MS, Renew, Renewed, Route, TICKET_MS};
use dn7_types::{RequestId, SequenceNumber};
use std::{num::NonZeroU32, time::Duration};
use thiserror::Error;

/// A rejected transition never grants authority or extends a deadline.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub enum StateError {
    /// Expiry, termination, clock reversal or an unrepresentable deadline.
    #[error("route unavailable")]
    Inactive,
    /// Wrong route, stale sequence, reused correlation or mismatched reply.
    #[error("unmatched route message")]
    Unmatched,
    /// Operation is not permitted in the current phase.
    #[error("invalid route transition")]
    State,
}

fn deadline(at: Duration, ttl: NonZeroU32) -> Result<Duration, StateError> {
    if ttl > LEASE_MS {
        return Err(StateError::State);
    }
    at.checked_add(Duration::from_millis(ttl.get().into()))
        .ok_or(StateError::Inactive)
}
fn next(previous: u64) -> Result<SequenceNumber, StateError> {
    previous
        .checked_add(1)
        .map(SequenceNumber::new)
        .ok_or(StateError::Inactive)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Ticket,
    Challenge,
    Ready,
    Stopped,
}

/// Server's state for one assignment on two already authenticated live links.
/// The durable registry separately enforces replacement and the highest route
/// epoch per installation. Never restore this state after disconnect or restart.
#[derive(Debug)]
pub struct Authority {
    route: Route,
    phase: Phase,
    last: Duration,
    proof_until: Duration,
    agent_until: Duration,
    relay_until: Duration,
    agent_sequence: u64,
    relay_sequence: u64,
}

impl Authority {
    /// Create only after checking live Agent and Relay generations and assigning
    /// a fresh, durable positive epoch. Start the ticket deadline at issuance.
    pub fn new(route: Route, now: Duration) -> Result<Self, StateError> {
        if route.route_epoch.get() == 0 {
            return Err(StateError::Unmatched);
        }
        Ok(Self {
            route,
            phase: Phase::Ticket,
            last: now,
            proof_until: deadline(now, TICKET_MS)?,
            agent_until: deadline(now, LEASE_MS)?,
            relay_until: Duration::ZERO,
            agent_sequence: 0,
            relay_sequence: 0,
        })
    }
    /// Identity against which all callbacks and revocations must be matched.
    pub fn route(&self) -> Route {
        self.route
    }
    /// Earliest current monotonic deadline. Zero once stopped.
    pub fn expires(&self) -> Duration {
        match self.phase {
            Phase::Ticket | Phase::Challenge => self.proof_until.min(self.agent_until),
            Phase::Ready => self.agent_until.min(self.relay_until),
            Phase::Stopped => Duration::ZERO,
        }
    }
    /// Check on each entry and immediately before making a positive reply.
    pub fn check(&mut self, now: Duration) -> Result<(), StateError> {
        if now < self.last || now >= self.expires() {
            self.stop();
            return Err(StateError::Inactive);
        }
        self.last = now;
        Ok(())
    }
    /// Both authenticated paths have completed their proof and remain live.
    pub fn ready(&mut self, now: Duration) -> bool {
        self.check(now).is_ok() && self.phase == Phase::Ready
    }
    fn matching(&mut self, route: Route, now: Duration) -> Result<(), StateError> {
        if self.route != route {
            return Err(StateError::Unmatched);
        }
        self.check(now)
    }
    /// Consume once after checking the ticket, mTLS peer and active Relay
    /// generation. Send a fresh challenge only after committing redemption.
    pub fn redeem(&mut self, route: Route, now: Duration) -> Result<(), StateError> {
        self.matching(route, now)?;
        if self.phase != Phase::Ticket {
            return Err(StateError::State);
        }
        let until = deadline(now, LEASE_MS)?;
        self.proof_until = deadline(now, TICKET_MS)?;
        self.relay_until = until;
        self.phase = Phase::Challenge;
        Ok(())
    }
    /// Consume once after checking the challenge on the original Agent control
    /// link. A Relay control message alone can never complete this step.
    pub fn confirm(&mut self, route: Route, now: Duration) -> Result<(), StateError> {
        self.matching(route, now)?;
        if self.phase != Phase::Challenge {
            return Err(StateError::State);
        }
        self.phase = Phase::Ready;
        Ok(())
    }
    fn extend(
        &mut self,
        request: Renew,
        now: Duration,
        agent: bool,
    ) -> Result<Renewed, StateError> {
        self.matching(request.route, now)?;
        if self.phase != Phase::Ready {
            return Err(StateError::State);
        }
        let (seq, until) = if agent {
            (&mut self.agent_sequence, &mut self.agent_until)
        } else {
            (&mut self.relay_sequence, &mut self.relay_until)
        };
        if request.sequence != next(*seq)? {
            return Err(StateError::Unmatched);
        }
        *until = deadline(now, LEASE_MS)?;
        *seq = request.sequence.get();
        Ok(Renewed {
            route: self.route,
            sequence: request.sequence,
            ttl_ms: LEASE_MS,
        })
    }
    /// Extend only the Agent leg on a live registered Agent connection.
    pub fn refresh(&mut self, request: Renew, now: Duration) -> Result<Renewed, StateError> {
        self.extend(request, now, true)
    }
    /// Extend only the Relay leg, while its exact standby connection is live.
    pub fn renew(&mut self, request: Renew, now: Duration) -> Result<Renewed, StateError> {
        self.extend(request, now, false)
    }
    /// Immediately and permanently suppress confirmation and renewal.
    pub fn stop(&mut self) {
        self.phase = Phase::Stopped
    }
}

/// One client-side leg. Use elapsed time from one monotonic origin throughout.
/// On a lost reply stop this leg and request a fresh allocation through Server.
#[derive(Debug)]
pub struct Lease {
    route: Route,
    last: Duration,
    until: Duration,
    renew_at: Duration,
    sequence: u64,
    previous: Option<RequestId>,
    pending: Option<(RequestId, Duration)>,
}

impl Lease {
    /// Count request transit time against the initial lifetime. Verify the
    /// endpoint and any independent credential expiry before constructing it.
    pub fn new(
        route: Route,
        ttl_ms: NonZeroU32,
        sent: Duration,
        now: Duration,
    ) -> Result<Self, StateError> {
        if route.route_epoch.get() == 0 {
            return Err(StateError::Unmatched);
        }
        let until = deadline(sent, ttl_ms)?;
        let mut state = Self {
            route,
            last: sent,
            until,
            renew_at: sent + (until - sent) / 2,
            sequence: 0,
            previous: None,
            pending: None,
        };
        state.check(now)?;
        Ok(state)
    }
    /// Complete identity of the original route.
    pub fn route(&self) -> Route {
        self.route
    }
    /// Local deadline, measured from the originating request.
    pub fn expires(&self) -> Duration {
        self.until
    }
    /// Recommended refresh time. If already due, check expiry first.
    pub fn renew_at(&self) -> Duration {
        self.renew_at
    }
    /// No delayed response, clock rollback or socket recovery can revive a leg.
    pub fn check(&mut self, now: Duration) -> Result<(), StateError> {
        if now < self.last || now >= self.until {
            self.stop();
            return Err(StateError::Inactive);
        }
        self.last = now;
        Ok(())
    }
    /// Start one renewal. The previous deadline stays in force during the RPC.
    pub fn begin(&mut self, id: RequestId, now: Duration) -> Result<Renew, StateError> {
        self.check(now)?;
        if self.pending.is_some() || self.previous == Some(id) {
            return Err(StateError::Unmatched);
        }
        let sequence = next(self.sequence)?;
        self.pending = Some((id, now));
        Ok(Renew {
            route: self.route,
            sequence,
        })
    }
    /// Accept only the outstanding correlation on the same authenticated leg.
    /// The caller selects the expected reply direction before invoking this.
    pub fn accept(
        &mut self,
        id: RequestId,
        reply: Renewed,
        now: Duration,
    ) -> Result<(), StateError> {
        self.check(now)?;
        let (expected, sent) = self.pending.ok_or(StateError::Unmatched)?;
        if expected != id || reply.route != self.route || reply.sequence != next(self.sequence)? {
            return Err(StateError::Unmatched);
        }
        let until = deadline(sent, reply.ttl_ms)?;
        self.until = until;
        self.renew_at = sent + (until - sent) / 2;
        self.pending = None;
        self.sequence = reply.sequence.get();
        self.previous = Some(id);
        self.check(now)
    }
    /// Permanently discard a revoked, replaced, disconnected or drained leg.
    pub fn stop(&mut self) {
        self.until = Duration::ZERO;
        self.renew_at = Duration::ZERO;
        self.pending = None
    }
}
