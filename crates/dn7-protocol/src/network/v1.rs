//! Invalidate network decisions and acknowledge application. A notice,
//! including a successful synchronization, never authorizes a data packet.

use crate::{route::v1::InstanceId, strict};
use dn7_policy::networks::{NetworkId, Region};
use dn7_types::{RelayId, RequestId};
use serde::{Deserialize, Serialize};

/// Private mTLS endpoint for registered carriers.
pub const CONTROL_PATH: &str = "/network/v1/control";
/// Maximum UTF-8 bytes in either direction, before JSON parsing.
pub const MAX_BYTES: usize = 1024;
/// Highest revision shared by the database and exact JavaScript integers.
pub const MAX_REVISION: u64 = 9_007_199_254_740_991;

/// Pinned credentials determine the endpoint. These fields only confirm it.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Carrier {
    /// Stable logical carrier.
    pub relay_id: RelayId,
    /// Registered instance of the control role.
    pub instance_id: InstanceId,
    /// Immutable operating partition, not an observation of a device.
    pub region: Region,
}

/// All transitions invalidate existing grants for the affected network.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Require fresh membership, key, region and lease checks before any new use.
    Recheck,
    /// Suspend forwarding, retaining membership information at the Server.
    Freeze,
    /// The carrier no longer serves this network.
    Withdraw,
}

/// One idempotent revision. The network ID is unrelated to any user-facing name.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    /// Network within the authenticated carrier's partition.
    pub network_id: NetworkId,
    /// Strictly increasing unless retransmitting the very same change.
    pub revision: u64,
    /// Desired invalidation.
    pub action: Action,
}

/// Direction is supplied by the endpoint, never inferred from a peer header.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Direction {
    /// Server sends a change or a catch-up barrier.
    Down,
    /// Relay echoes the complete command only after application.
    Up,
}

/// The same value must be observed in both directions on one live channel.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Notice {
    /// Fresh for every attempt, including replay after a lost receipt.
    pub request_id: RequestId,
    /// Authenticated destination.
    pub carrier: Carrier,
    /// Absence is a synchronization barrier. Explicit null is invalid.
    pub change: Option<Change>,
}

/// Opaque input error. No remote identifier or bytes survive in the error.
#[derive(thiserror::Error, Debug, Clone, Copy, PartialEq, Eq)]
#[error("invalid private network control frame")]
pub struct Invalid;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
enum Kind {
    #[serde(rename = "network.state")]
    State,
    #[serde(rename = "network.applied")]
    Applied,
    #[serde(rename = "network.sync")]
    Sync,
    #[serde(rename = "network.synced")]
    Synced,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    v: u8,
    #[serde(rename = "type")]
    kind: Kind,
    request_id: RequestId,
    #[serde(deserialize_with = "strict::object")]
    payload: Payload,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    #[serde(deserialize_with = "strict::object")]
    carrier: Carrier,
    #[serde(
        default,
        deserialize_with = "strict::optional_object",
        skip_serializing_if = "Option::is_none"
    )]
    change: Option<Change>,
}

impl Notice {
    fn kind(&self, direction: Direction) -> Result<Kind, Invalid> {
        if self
            .change
            .is_some_and(|c| !(1..=MAX_REVISION).contains(&c.revision))
        {
            return Err(Invalid);
        }
        Ok(match (direction, self.change.is_some()) {
            (Direction::Down, true) => Kind::State,
            (Direction::Down, false) => Kind::Sync,
            (Direction::Up, true) => Kind::Applied,
            (Direction::Up, false) => Kind::Synced,
        })
    }
}

/// Encode a command or its exact receipt. Each direction has its own message types.
pub fn encode(direction: Direction, value: &Notice) -> Result<Vec<u8>, Invalid> {
    let raw = serde_json::to_vec(&Frame {
        v: 1,
        kind: value.kind(direction)?,
        request_id: value.request_id,
        payload: Payload {
            carrier: value.carrier,
            change: value.change,
        },
    })
    .map_err(|_| Invalid)?;
    if raw.len() > MAX_BYTES {
        return Err(Invalid);
    }
    Ok(raw)
}

/// Parse the original text frame and reject any direction or shape mismatch.
/// The caller separately verifies the pinned carrier and request correlation.
pub fn decode(direction: Direction, raw: &[u8]) -> Result<Notice, Invalid> {
    if raw.len() > MAX_BYTES {
        return Err(Invalid);
    }
    let frame: Frame = strict::from_slice(raw).map_err(|_| Invalid)?;
    let value = Notice {
        request_id: frame.request_id,
        carrier: frame.payload.carrier,
        change: frame.payload.change,
    };
    if frame.v != 1 || frame.kind != value.kind(direction)? {
        return Err(Invalid);
    }
    Ok(value)
}
