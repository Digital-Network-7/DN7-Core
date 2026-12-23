use super::codec::{object_field, present, present_object};
use dn7_types::{
    BasisPoints, BitsPerSecond, ByteCount, DeviceId, InvalidId, RequestId, SequenceNumber,
    UtcTimestamp,
};
use serde::{Deserialize, Deserializer, Serialize};
use std::{fmt, num::NonZeroU32, str::FromStr};
use thiserror::Error;

// Reuse Core's strict UUIDv4 parser. These nominal wrappers keep each identifier
// distinct from request IDs and from other identifiers at call sites.
macro_rules! id {
    ($kind:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $kind(RequestId);

        impl FromStr for $kind {
            type Err = InvalidId;
            fn from_str(raw: &str) -> Result<Self, Self::Err> {
                raw.parse().map(Self)
            }
        }
        impl fmt::Debug for $kind {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($kind), "([redacted])"))
            }
        }
        impl fmt::Display for $kind {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }
    };
}

id!(
    AgentId,
    "One installation. Re-enrollment creates a new identifier."
);
id!(
    BootId,
    "One running process. Generate a fresh value on every start."
);
id!(
    ControlId,
    "A new authenticated control incarnation on each registration."
);
id!(
    PairingId,
    "The immutable enrollment reviewed by the account holder."
);
id!(
    PreviewId,
    "Single-use proof of which preview the current login saw."
);

/// Invalid short pairing code.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Error)]
#[error("expected eight ASCII digits")]
pub struct InvalidCode;

/// Short-lived lookup code. It cannot confirm a binding or authenticate a device.
#[derive(Clone, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct PairingCode(String);

impl FromStr for PairingCode {
    type Err = InvalidCode;
    fn from_str(value: &str) -> Result<Self, InvalidCode> {
        if value.len() != 8 || !value.bytes().all(|b| b.is_ascii_digit()) {
            return Err(InvalidCode);
        }
        Ok(Self(value.to_owned()))
    }
}
impl<'de> Deserialize<'de> for PairingCode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}
impl fmt::Debug for PairingCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PairingCode([redacted])")
    }
}
impl PairingCode {
    /// Reveal only to the local operator or an authenticated enrollment handler.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

/// A logical device and its exact installation. Neither field identifies an account.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    /// Device retained across a confirmed replacement.
    pub device_id: DeviceId,
    /// Installation that is invalidated on replacement.
    pub agent_id: AgentId,
}

/// User-recognizable label on a new enrollment connection.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    /// Display as untrusted plain text.
    pub device_name: String,
}

/// The Server reserves a pending entry on the current authenticated transport.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pending {
    /// Compare this full identifier on the device and in the owner preview.
    pub pairing_id: PairingId,
    /// Code used to request a preview.
    pub code: PairingCode,
    /// Exclusive deadline.
    pub expires_at: UtcTimestamp,
}

/// Authenticated browser requests a preview. Server resolves the account from its session.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    /// Code shown on the new device.
    pub code: PairingCode,
    /// Present only for explicit replacement of an owned installation.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_object"
    )]
    pub replace: Option<Binding>,
}

/// Immutable preview bound to one authenticated account and login context.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Previewed {
    /// Enrollment shown to the user.
    pub pairing_id: PairingId,
    /// Short-lived, single-use challenge, unrelated to the short code.
    pub preview_id: PreviewId,
    /// Exact name shown on the device.
    pub device_name: String,
    /// Exclusive challenge deadline, no later than the enrollment deadline.
    pub expires_at: UtcTimestamp,
    /// The existing binding the owner is about to replace.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_object"
    )]
    pub replace: Option<Binding>,
}

/// Explicit approval of exactly the reviewed operation.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Confirm {
    /// Must match the pending entry and the preview.
    pub pairing_id: PairingId,
    /// Must match the challenge issued to this same login.
    pub preview_id: PreviewId,
    /// Only an explicit true value is accepted.
    pub confirm: bool,
}

/// Result after the binding and any replacement have committed.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bound {
    /// Approved enrollment.
    pub pairing_id: PairingId,
    /// New binding, without any associated credential.
    #[serde(deserialize_with = "object_field")]
    pub binding: Binding,
}

/// Sent after authenticating a bound device to Server.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Register {
    /// Must match the authenticated installation and stored device.
    #[serde(deserialize_with = "object_field")]
    pub binding: Binding,
    /// Current process start.
    pub boot_id: BootId,
    /// Agent build version, for example 0.1.0.
    pub software_version: String,
    /// Whether host observations can accompany heartbeats.
    pub supports_metrics: bool,
}

/// All callbacks and observations are bound to this exact live channel.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Control {
    /// Current installation and logical device.
    #[serde(deserialize_with = "object_field")]
    pub binding: Binding,
    /// Agent process.
    pub boot_id: BootId,
    /// Server-assigned incarnation, distinct on every successful registration.
    pub control_id: ControlId,
}

/// A registration acknowledgment confers no Relay or SSH permission.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registered {
    /// Exact registered channel.
    #[serde(deserialize_with = "object_field")]
    pub control: Control,
    /// Expected interval. Server expires presence after three missed periods.
    pub heartbeat_ms: NonZeroU32,
}

/// RAM counters from one sample.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Memory {
    /// Host RAM in bytes.
    pub total_bytes: ByteCount,
    /// Estimated available RAM.
    pub available_bytes: ByteCount,
}

/// Capacity on the root filesystem, excluding reserved free space from use.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filesystem {
    /// Total capacity.
    pub total_bytes: ByteCount,
    /// Allocated bytes.
    pub used_bytes: ByteCount,
    /// Available to an unprivileged process.
    pub available_bytes: ByteCount,
}

/// Totals and optional rates. These counters cannot establish billable usage.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    /// Incoming bytes across non-loopback interfaces.
    pub received_bytes: ByteCount,
    /// Outgoing bytes across non-loopback interfaces.
    pub sent_bytes: ByteCount,
    /// Incoming bit rate over the latest sample if comparable.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub receive_bps: Option<BitsPerSecond>,
    /// Outgoing bit rate over the latest sample if comparable.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub send_bps: Option<BitsPerSecond>,
}

/// A single low-frequency sample, independent of presence.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Metrics {
    /// Whole milliseconds between observations.
    pub elapsed_ms: NonZeroU32,
    /// Aggregate load in basis points, omitted on counter reset or zero ticks.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub cpu_busy_bp: Option<BasisPoints>,
    /// Host memory.
    #[serde(deserialize_with = "object_field")]
    pub memory: Memory,
    /// Root filesystem.
    #[serde(deserialize_with = "object_field")]
    pub root_filesystem: Filesystem,
    /// Host traffic counters.
    #[serde(deserialize_with = "object_field")]
    pub network: Network,
}

/// Periodic observation on the authenticated control link.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Heartbeat {
    /// Exact live link.
    #[serde(deserialize_with = "object_field")]
    pub control: Control,
    /// Positive counter increasing within this control incarnation.
    pub seq: SequenceNumber,
    /// Omit when observations are unavailable or disabled.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_object"
    )]
    pub metrics: Option<Metrics>,
}

/// Server acknowledgment of a fresh, accepted heartbeat.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Received {
    /// Echoed identity.
    #[serde(deserialize_with = "object_field")]
    pub control: Control,
    /// Echoed observation number.
    pub seq: SequenceNumber,
}

/// Bounded failure categories without arbitrary error text.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCode {
    /// Unsupported or malformed message.
    Invalid,
    /// No valid permission or pairing.
    Denied,
    /// A stale or already consumed operation.
    Conflict,
    /// Retry after Server's requested minimum, with backoff.
    Busy,
}

/// A correlated rejection never carries a credential or arbitrary log text.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    /// Machine-readable outcome.
    #[serde(deserialize_with = "super::codec::string_enum")]
    pub code: FailureCode,
    /// Optional positive minimum for busy responses only.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub retry_after_ms: Option<NonZeroU32>,
}

pub(super) fn valid_name(value: &str) -> bool {
    (1..=80).contains(&value.chars().count())
        && value.trim() == value
        && !value
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

impl Metrics {
    /// Validate the relationship between totals and individual counters.
    pub fn is_valid(&self) -> bool {
        self.memory.total_bytes.get() > 0
            && self.memory.available_bytes <= self.memory.total_bytes
            && self.root_filesystem.total_bytes.get() > 0
            && self
                .root_filesystem
                .used_bytes
                .get()
                .checked_add(self.root_filesystem.available_bytes.get())
                .is_some_and(|total| total <= self.root_filesystem.total_bytes.get())
    }
}

impl Register {
    pub(super) fn valid(&self) -> bool {
        let fields = self.software_version.split('.');
        fields.clone().count() == 3
            && fields.into_iter().all(|part| {
                (part == "0" || !part.starts_with('0'))
                    && part.bytes().all(|b| b.is_ascii_digit())
                    && part.parse::<u16>().is_ok()
            })
    }
}
impl Previewed {
    pub(super) fn valid(&self) -> bool {
        self.pairing_id.0 != self.preview_id.0 && valid_name(&self.device_name)
    }
}
