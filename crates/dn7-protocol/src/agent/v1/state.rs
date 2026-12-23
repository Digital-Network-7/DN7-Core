//! Pure guards for the independently authenticated Server handlers.
//! The application still serializes persistence and enforces transport ownership.
use super::model::*;
use dn7_types::{AccountId, RequestId, SequenceNumber, UtcTimestamp};
use std::time::Duration;
use thiserror::Error;

/// Rejections never disclose owner, installation or code details to the peer.
#[derive(Debug, Error, Clone, Copy, Eq, PartialEq)]
pub enum TransitionError {
    /// The event belongs to another attempt, login or device.
    #[error("agent context mismatch")]
    Mismatch,
    /// Confirmation is not explicit or the challenge is no longer live.
    #[error("agent confirmation unavailable")]
    Confirmation,
    /// The active connection is closed or its deadline has elapsed.
    #[error("agent presence expired")]
    Expired,
    /// Duplicate or out-of-order observation.
    #[error("agent sequence is not increasing")]
    Sequence,
    /// An unavailable, inconsistent or unnegotiated observation was supplied.
    #[error("agent metrics not accepted")]
    Metrics,
}

/// Trusted local metadata, never taken from an Agent payload.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct BrowserContext {
    /// Account resolved by Server authentication.
    pub account: AccountId,
    /// Internal login generation, distinct from a bearer cookie.
    pub login: RequestId,
}

/// One pending approval. No device credential, pairing code or browser cookie
/// is retained. Persist the same fields and consume atomically with the pairing.
pub struct Approval {
    login: BrowserContext,
    preview: Previewed,
    issued_at: UtcTimestamp,
    used: bool,
}

impl Approval {
    /// Bind a Server-generated preview to one immutable enrollment. The caller
    /// must first rate-limit the code lookup and verify ownership of a replacement.
    pub fn issue(
        login: BrowserContext,
        start: &Start,
        pending: &Pending,
        lookup: &Preview,
        preview: Previewed,
        now: UtcTimestamp,
    ) -> Result<Self, TransitionError> {
        if pending.code != lookup.code
            || pending.pairing_id != preview.pairing_id
            || lookup.replace != preview.replace
            || start.device_name != preview.device_name
            || !preview.valid()
        {
            return Err(TransitionError::Mismatch);
        }
        if now >= preview.expires_at || preview.expires_at > pending.expires_at {
            return Err(TransitionError::Confirmation);
        }
        Ok(Self {
            login,
            preview,
            issued_at: now,
            used: false,
        })
    }

    /// Consume the challenge exactly once. Recheck the old installation under
    /// the same transaction, with the current authenticated login. The caller
    /// must also check the pending identity is still present and not already bound.
    pub fn consume(
        &mut self,
        login: BrowserContext,
        confirm: &Confirm,
        current_replacement: Option<Binding>,
        now: UtcTimestamp,
    ) -> Result<&Previewed, TransitionError> {
        if self.used || !confirm.confirm || now < self.issued_at || now >= self.preview.expires_at {
            return Err(TransitionError::Confirmation);
        }
        if login != self.login
            || self.preview.pairing_id != confirm.pairing_id
            || self.preview.preview_id != confirm.preview_id
            || current_replacement != self.preview.replace
        {
            return Err(TransitionError::Mismatch);
        }
        self.used = true;
        Ok(&self.preview)
    }
}

/// Server-side freshness for a single authenticated control incarnation.
/// Use readings from one monotonic clock. Never restore presence after restart.
pub struct Presence {
    registration: Registered,
    metrics_enabled: bool,
    last_seq: SequenceNumber,
    observed: Duration,
    deadline: Option<Duration>,
}

impl Presence {
    /// Start only after checking the independent device credential and replacing
    /// old control handles. The Server chooses the new control ID and interval.
    pub fn start(
        authenticated: Binding,
        request: &Register,
        reply: Registered,
        now: Duration,
    ) -> Result<Self, TransitionError> {
        if request.binding != authenticated
            || reply.control.binding != authenticated
            || request.boot_id != reply.control.boot_id
            || !request.valid()
        {
            return Err(TransitionError::Mismatch);
        }
        let until = deadline(reply, now).ok_or(TransitionError::Expired)?;
        Ok(Self {
            registration: reply,
            metrics_enabled: request.supports_metrics,
            last_seq: SequenceNumber::new(0),
            observed: now,
            deadline: Some(until),
        })
    }

    /// The deadline is exclusive. Expiry or monotonic clock regression is terminal.
    pub fn is_online(&mut self, now: Duration) -> bool {
        if now < self.observed || self.deadline.is_none_or(|until| now >= until) {
            self.stop();
            return false;
        }
        self.observed = now;
        true
    }

    /// Stop immediately on a known disconnect, replacement or revocation.
    pub fn stop(&mut self) {
        self.deadline = None;
    }

    /// Accept only a fresh observation from the current live control channel.
    /// Route and session permissions are independent and are never extended here.
    pub fn accept(&mut self, ping: &Heartbeat, now: Duration) -> Result<Received, TransitionError> {
        if ping.control != self.registration.control {
            return Err(TransitionError::Mismatch);
        }
        if !self.is_online(now) {
            return Err(TransitionError::Expired);
        }
        if ping.seq <= self.last_seq {
            return Err(TransitionError::Sequence);
        }
        if ping
            .metrics
            .is_some_and(|m| !self.metrics_enabled || !m.is_valid())
        {
            return Err(TransitionError::Metrics);
        }
        self.deadline = deadline(self.registration, now);
        if self.deadline.is_none() {
            return Err(TransitionError::Expired);
        }
        self.last_seq = ping.seq;
        Ok(Received {
            control: ping.control,
            seq: ping.seq,
        })
    }
}

fn deadline(registration: Registered, now: Duration) -> Option<Duration> {
    let ms = 3 * u64::from(registration.heartbeat_ms.get());
    now.checked_add(Duration::from_millis(ms))
}
