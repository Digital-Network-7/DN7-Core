//! Personal network eligibility is computed over all retained configurations.
//! The membership limit never depends on device count or active sessions.

use crate::{DAY, MAX_TIME};
use dn7_types::{InvalidId, RequestId};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    str::FromStr,
};
use thiserror::Error;

/// A permanent private network identity, distinct from a session or device ID.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NetworkId(RequestId);

impl FromStr for NetworkId {
    type Err = InvalidId;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.parse().map(Self)
    }
}
impl fmt::Display for NetworkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Network egress partitions. An unknown result must never default to either.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Region {
    /// Mainland China.
    Mainland,
    /// All other regions, including Hong Kong, Macao and Taiwan.
    Overseas,
}

/// Personal subscription. It has no effect on operator roles or route selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    /// One mainland network.
    Free,
    /// Two networks shared across regions.
    Pro,
    /// Five networks shared across regions.
    Ultra,
}
impl Tier {
    /// Total number of concurrently eligible private networks.
    pub const fn limit(self) -> usize {
        match self {
            Self::Free => 1,
            Self::Pro => 2,
            Self::Ultra => 5,
        }
    }
    /// Region compatibility. Check this before consuming a slot.
    pub const fn permits(self, r: Region) -> bool {
        !matches!((self, r), (Self::Free, Region::Overseas))
    }
    /// Internal service order, independent of the two public display labels.
    pub const fn priority(self) -> u8 {
        match self {
            Self::Ultra => 1,
            Self::Pro => 2,
            Self::Free => 3,
        }
    }
    /// Plan ceiling for one user across all directions and nodes, in bits/s.
    pub const fn peak_bps(self) -> u64 {
        if matches!(self, Self::Free) {
            10_000_000
        } else {
            30_000_000
        }
    }
}

/// One persistent configuration. The owner is implied by the transaction scope.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct Network {
    /// Immutable ID.
    pub id: NetworkId,
    /// Set at creation and never updated.
    pub region: Region,
    /// A unique positive sequence assigned in the creation transaction.
    pub created: u64,
}

/// Eligibility alone does not authorize forwarding.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Counts against the current plan and permits independent member checks.
    Eligible,
    /// The current plan cannot serve the configured region.
    FrozenRegion,
    /// The eligible networks ahead of this network used all available slots.
    FrozenLimit,
}

/// Invalid inputs must never create extra slots or silently drop a preference.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Error)]
pub enum PolicyError {
    /// Duplicate network, invalid creation order or conflicting owner snapshot.
    #[error("inconsistent private network inventory")]
    Inventory,
    /// A preference refers to a missing network or occurs more than once.
    #[error("inconsistent retention order")]
    Order,
}

/// Return one decision in input order per network. Explicit preferences win.
/// Unspecified networks follow in creation order. Incompatible networks never
/// consume slots. The same calculation drives preview, expiry and restoration.
pub fn decide(
    tier: Tier,
    networks: &[Network],
    preferences: &[NetworkId],
) -> Result<Vec<Status>, PolicyError> {
    let mut order = HashMap::new();
    for (rank, &id) in preferences.iter().enumerate() {
        if order.insert(id, rank).is_some() {
            return Err(PolicyError::Order);
        }
    }
    let mut seen = HashSet::new();
    let mut serials = HashSet::new();
    let mut eligible = Vec::new();
    let mut states = vec![Status::FrozenRegion; networks.len()];
    for (index, net) in networks.iter().enumerate() {
        if net.created == 0 || !seen.insert(net.id) || !serials.insert(net.created) {
            return Err(PolicyError::Inventory);
        }
        let rank = order.remove(&net.id).unwrap_or(usize::MAX);
        if tier.permits(net.region) {
            states[index] = Status::FrozenLimit;
            eligible.push((rank, net.created, index));
        }
    }
    if !order.is_empty() {
        return Err(PolicyError::Order);
    }
    eligible.sort_unstable();
    for (_, _, index) in eligible.into_iter().take(tier.limit()) {
        states[index] = Status::Eligible;
    }
    Ok(states)
}

/// Nearest outstanding downgrade notice, in days. Persist a receipt per
/// membership revision and milestone so a reconnect cannot repeat delivery.
pub fn notice(now: u64, ends_at: u64) -> Option<u8> {
    let delta = ends_at.checked_sub(now)?;
    if delta == 0 || ends_at > MAX_TIME {
        return None;
    }
    [1, 3, 7]
        .into_iter()
        .find(|days| delta <= u64::from(*days) * DAY)
}

/// Evidence from one trusted network observer. The observer must invalidate
/// this value on a reconnect or a change in the observed source address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observation {
    /// Region resolved from the actual connection source, if conclusive.
    pub region: Option<Region>,
    /// Time of independent source verification in UTC seconds.
    pub at: u64,
    /// The current authenticated connection generation.
    pub generation: RequestId,
}

/// Both independent observers must agree for this device generation. Return
/// the exclusive recheck deadline. A caller must still verify the peer key,
/// allocation, network version, owner and session lifetime.
pub fn verified_until(
    required: Region,
    generation: RequestId,
    server: Observation,
    relay: Observation,
    now: u64,
) -> Option<u64> {
    if now > MAX_TIME {
        return None;
    }
    let mut until = MAX_TIME;
    for seen in [server, relay] {
        if seen.region != Some(required)
            || seen.generation != generation
            || seen.at == 0
            || seen.at > now
        {
            return None;
        }
        until = until.min(seen.at.checked_add(DAY)?)
    }
    (until > now).then_some(until)
}
