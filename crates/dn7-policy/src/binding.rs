//! A binding names one device and one active Relay. The platform can prefetch
//! a handover, but this module never creates an authorization or opens a socket.
//! All times are UTC seconds supplied by an authenticated clock.

use crate::{DAY, MAX_REVISION, MAX_TIME};
use dn7_types::{DeviceId, RelayId};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Offset of the planned handover from node expiry.
pub const HANDOVER_LEAD: u64 = 2 * DAY;
/// Next Beijing midnight, strictly after the observation. UTC+08 has no
/// daylight saving transitions in the operational range.
pub fn next_check(now: u64) -> Option<u64> {
    if now > MAX_TIME {
        return None;
    }
    let dt = DAY - (now + 28_800) % DAY;
    (now + dt <= MAX_TIME).then_some(now + dt)
}

/// The node identity and a hard expiry, where one is configured.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    /// Controlled Relay identity, independent of endpoint or certificate.
    pub relay: RelayId,
    /// Exclusive retirement time. No admission at or after this instant.
    #[serde(deserialize_with = "Option::deserialize")]
    pub expires_at: Option<u64>,
}
impl Node {
    /// Check retirement only. Health and service authorization are separate.
    pub fn available(self, now: u64) -> bool {
        now <= MAX_TIME && self.expires_at.is_none_or(|v| v <= MAX_TIME && v > now)
    }
}

/// Immutable assignment revision. Validate before saving or using the plan.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    /// Device bound to this exact revision.
    pub device: DeviceId,
    /// Monotone per-device revision. No wraparound or reuse.
    pub revision: u64,
    /// Only this node can receive new tasks until handover is confirmed.
    pub current: Node,
    /// Optional successor. The switch time derives from the current expiry.
    #[serde(deserialize_with = "Option::deserialize")]
    pub successor: Option<Node>,
}

/// Result of checking a cached plan against a trusted device and server clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Current node has not reached the handover time.
    Stay(RelayId),
    /// Request confirmation on a new connection. Once accepted, Server must
    /// publish a higher revision for subsequent admissions.
    Confirm(RelayId),
    /// No usable replacement. Alert and keep only separately authorized work.
    Alert(RelayId),
    /// Current and successor are unavailable. Do not attempt another route.
    Block,
}

/// Invalid or stale plans cannot replace an accepted revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum InvalidBinding {
    /// Incorrect device ID.
    #[error("different device")]
    Device,
    /// Invalid timestamp, version or replacement.
    #[error("invalid relay binding")]
    Plan,
    /// An older revision or a conflicting payload with the same revision.
    #[error("stale or conflicting relay binding")]
    Stale,
}
impl Binding {
    /// Validate a plan before storing it. Equal revisions are idempotent
    /// exclusively when the complete payload is identical.
    pub fn check(self, device: DeviceId, previous: Option<Self>) -> Result<(), InvalidBinding> {
        if self.device != device || previous.is_some_and(|v| v.device != device) {
            return Err(InvalidBinding::Device);
        }
        if self.revision == 0 || self.revision > MAX_REVISION || !self.current.available(0) {
            return Err(InvalidBinding::Plan);
        }
        if let Some(next) = self.successor {
            let end = self.current.expires_at.ok_or(InvalidBinding::Plan)?;
            if next.relay == self.current.relay || !next.available(end) {
                return Err(InvalidBinding::Plan);
            }
        }
        if let Some(old) = previous
            && (old.revision > self.revision || (old.revision == self.revision && old != self))
        {
            return Err(InvalidBinding::Stale);
        }
        Ok(())
    }
    /// UTC instant for the cutover or the missing-replacement alarm.
    pub fn change_at(self) -> Option<u64> {
        self.current
            .expires_at
            .map(|v| v.saturating_sub(HANDOVER_LEAD))
    }
    /// Evaluate startup, reconnect or an exact timer. A confirmation still
    /// requires an authenticated connection and a current Server decision.
    pub fn action(self, device: DeviceId, now: u64) -> Result<Action, InvalidBinding> {
        self.check(device, None)?;
        if now == 0 || now > MAX_TIME {
            return Err(InvalidBinding::Plan);
        }
        if self.change_at().is_none_or(|at| now < at) {
            return Ok(Action::Stay(self.current.relay));
        }
        if let Some(next) = self.successor.filter(|node| node.available(now)) {
            return Ok(Action::Confirm(next.relay));
        }
        if self.current.available(now) {
            Ok(Action::Alert(self.current.relay))
        } else {
            Ok(Action::Block)
        }
    }
    /// Schedule the next query or cutover without waiting a full day if the
    /// node expires or the switch falls between two Beijing midnights.
    pub fn wake_at(self, now: u64) -> Result<Option<u64>, InvalidBinding> {
        self.action(self.device, now)?;
        Ok([
            next_check(now),
            self.change_at(),
            self.current.expires_at,
            self.successor.and_then(|n| n.expires_at),
        ]
        .into_iter()
        .flatten()
        .filter(|v| *v > now)
        .min())
    }
}
