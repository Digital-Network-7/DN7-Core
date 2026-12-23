use super::{Error, LEASE_MS, STANDBY_PATH, TICKET_MS, codec::object_field};
use crate::agent::v1::Control;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use dn7_types::{InvalidId, RelayId, RequestId, SequenceNumber, UtcTimestamp};
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    num::NonZeroU32,
    str::FromStr,
};

macro_rules! id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(RequestId);

        impl $name {
            /// The underlying canonical UUIDv4.
            pub fn value(self) -> RequestId {
                self.0
            }
        }
        impl From<RequestId> for $name {
            fn from(value: RequestId) -> Self {
                Self(value)
            }
        }
        impl FromStr for $name {
            type Err = InvalidId;
            fn from_str(raw: &str) -> Result<Self, Self::Err> {
                raw.parse().map(Self)
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }
    };
}

id!(
    RouteId,
    "One allocation. A new allocation always has a new ID."
);
id!(InstanceId, "One boot of one authorized Relay process.");
id!(
    RelayControlId,
    "One authenticated Relay control generation allocated by Server."
);
id!(
    PeerId,
    "A provisioning reference for the dedicated standby client certificate."
);

macro_rules! secret {
    ($name:ident, $prefix:literal, $doc:literal) => {
        #[doc = $doc]
        #[derive(Serialize, Deserialize, Eq, PartialEq)]
        #[serde(try_from = "String")]
        pub struct $name(String);
        impl $name {
            /// For the intended authenticated exchange only. Never log this value.
            pub fn expose(&self) -> &str {
                &self.0
            }
        }
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "([REDACTED])"))
            }
        }
        impl TryFrom<String> for $name {
            type Error = Error;
            fn try_from(value: String) -> Result<Self, Error> {
                let text = value.strip_prefix($prefix).ok_or(Error::Invalid)?;
                if text.len() != 43 || URL_SAFE_NO_PAD.decode_slice(text, &mut [0u8; 32]) != Ok(32)
                {
                    return Err(Error::Invalid);
                }
                Ok(Self(value))
            }
        }
        impl FromStr for $name {
            type Err = Error;
            fn from_str(value: &str) -> Result<Self, Error> {
                if value.len() != $prefix.len() + 43 {
                    return Err(Error::Invalid);
                }
                Self::try_from(value.to_owned())
            }
        }
    };
}
secret!(
    Ticket,
    "dn7r1_",
    "A single redemption capability issued only on the live Agent control link."
);
secret!(
    Challenge,
    "dn7c1_",
    "One redemption receipt returned through Relay for confirmation on Agent control."
);

/// The complete, immutable route identity. It confers no permission on its own.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    /// The precise installation, device, boot and Server control incarnation.
    #[serde(deserialize_with = "object_field")]
    pub control: Control,
    /// Unique assignment, never reused.
    pub route_id: RouteId,
    /// Strictly increasing positive generation persisted per installation.
    pub route_epoch: SequenceNumber,
    /// Approved logical Relay.
    pub relay_id: RelayId,
    /// Current process on that Relay.
    pub instance_id: InstanceId,
    /// Current independent mTLS control connection for that instance.
    pub relay_control_id: RelayControlId,
    /// Must match the actual Agent standby certificate seen by Relay.
    pub peer_id: PeerId,
}

/// Accept only the literal loopback address, explicit nonzero port and exact
/// standby path. Callers must additionally match independent local provisioning.
pub fn standby_endpoint(url: &str) -> Result<SocketAddr, Error> {
    let raw = url
        .strip_prefix("wss://")
        .and_then(|s| s.strip_suffix(STANDBY_PATH))
        .ok_or(Error::Invalid)?;
    let endpoint: SocketAddr = raw.parse().map_err(|_| Error::Invalid)?;
    let local = matches!(
        endpoint.ip(),
        IpAddr::V4(Ipv4Addr::LOCALHOST) | IpAddr::V6(Ipv6Addr::LOCALHOST)
    );
    // Rebuild without IPv6 scope data. A parsed address may otherwise retain
    // a zone and still round-trip through Display.
    if !local
        || endpoint.port() == 0
        || SocketAddr::new(endpoint.ip(), endpoint.port()).to_string() != raw
    {
        return Err(Error::Invalid);
    }
    Ok(endpoint)
}

/// Allocation reply. Neither the ticket nor the endpoint may survive a restart.
#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assigned {
    /// Full route identity.
    #[serde(deserialize_with = "object_field")]
    pub route: Route,
    /// Exact local WSS endpoint, checked independently before collecting a ticket.
    pub relay_url: String,
    /// Initial Agent-side duration measured from sending Allocate.
    pub ttl_ms: NonZeroU32,
    /// Independent wall-clock upper bound for the initial assignment.
    pub expires_at: UtcTimestamp,
    /// One fresh ticket, consumed locally before starting a single dial.
    pub ticket: Ticket,
    /// Redemption duration measured from sending Allocate.
    pub ticket_ttl_ms: NonZeroU32,
    /// Independent wall-clock bound for the ticket.
    pub ticket_expires_at: UtcTimestamp,
}

impl Assigned {
    pub(super) fn valid(&self) -> bool {
        self.ttl_ms <= LEASE_MS
            && self.ticket_ttl_ms <= TICKET_MS
            && self.ticket_ttl_ms <= self.ttl_ms
            && self.ticket_expires_at.unix_millis() <= self.expires_at.unix_millis()
            && standby_endpoint(&self.relay_url).is_ok()
    }
}

/// Agent sends Open to Relay once. Relay forwards the same fields to Server
/// in Redeem after matching the dedicated mTLS identity with the peer ID.
#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Open {
    /// Exact route on both connections.
    #[serde(deserialize_with = "object_field")]
    pub route: Route,
    /// One-time standby ticket.
    pub ticket: Ticket,
}

/// Reply to successful online redemption on the active Relay generation.
#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Granted {
    /// Must match the entire redemption.
    #[serde(deserialize_with = "object_field")]
    pub route: Route,
    /// Send once to the matching Agent standby connection.
    pub challenge: Challenge,
    /// Initial Relay duration measured from sending Redeem.
    pub ttl_ms: NonZeroU32,
}

/// Relay returns the challenge to Agent. Only the exact Agent control link
/// can submit the proof, and only Server can mark that assignment ready.
#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    /// Full route identity.
    #[serde(deserialize_with = "object_field")]
    pub route: Route,
    /// Single-use proof. Never a tunnel or login credential.
    pub challenge: Challenge,
}

/// A renewal belongs to one authenticated leg. Each starts at one.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Renew {
    /// Current route only.
    #[serde(deserialize_with = "object_field")]
    pub route: Route,
    /// Strictly increasing positive sequence number.
    pub sequence: SequenceNumber,
}

/// Renewal reply. A delayed reply cannot revive an expired leg.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Renewed {
    /// Exact route in the request.
    #[serde(deserialize_with = "object_field")]
    pub route: Route,
    /// Exact sequence in the request.
    pub sequence: SequenceNumber,
    /// Duration measured from the corresponding send.
    pub ttl_ms: NonZeroU32,
}

/// No current assignment. Retry through Server only, without an old endpoint.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wait {
    /// Minimum delay before an Agent allocation request.
    pub retry_after_ms: NonZeroU32,
}
