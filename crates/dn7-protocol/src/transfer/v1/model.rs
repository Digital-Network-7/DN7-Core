use super::{
    Body, Error, LeaseId, Path, Ticket, TransferId,
    codec::{self, string_enum},
};
use dn7_types::{ByteCount, DeviceId, IdentityId, RequestId, SequenceNumber, UtcTimestamp};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

/// Exactly one capability for one remote operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    /// Read direct entries of one approved directory.
    List,
    /// Publish one new regular file without replacing another.
    Upload,
    /// Read one existing regular file.
    Download,
}
impl Operation {
    /// Fixed Relay HTTP verb.
    pub fn method(self) -> &'static str {
        match self {
            Self::Upload => "PUT",
            Self::Download | Self::List => "GET",
        }
    }
    /// Exact request path. File names and secrets never enter the URL.
    pub fn route(self, id: TransferId) -> String {
        let op = match self {
            Self::Upload => "upload",
            Self::Download => "download",
            Self::List => "list",
        };
        format!("/transfer/v1/{op}/{id}")
    }
}

/// POST /api/v1/transfers on the same authenticated origin as the inventory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Create {
    /// A stored device owned by the authenticated account.
    pub device_id: DeviceId,
    /// The approved stored identity.
    pub identity_id: IdentityId,
    /// Requested operation.
    #[serde(deserialize_with = "string_enum")]
    pub operation: Operation,
    /// Exact root-relative name.
    pub path: Path,
    /// Exact upload size including zero. Absent for list and download.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "codec::present"
    )]
    pub upload_bytes: Option<ByteCount>,
}

/// Response to creation. Do not log the serialized body.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Issued {
    /// Identifier for authenticated status and cancellation.
    pub transfer_id: TransferId,
    /// Bound task kind.
    #[serde(deserialize_with = "string_enum")]
    pub operation: Operation,
    /// Complete, canonical HTTPS target, without redirects or query parameters.
    pub relay_url: String,
    /// One-use capability for an Authorization header.
    pub ticket: Ticket,
    /// Deadline to redeem the ticket.
    pub expires_at: UtcTimestamp,
}
impl Issued {
    /// Match the original operation, independently provisioned HTTPS origin,
    /// route and current time before sending authorization or opening a body.
    pub fn check_destination(
        &self,
        origin: &str,
        op: Operation,
        now: UtcTimestamp,
    ) -> Result<(), Error> {
        if self.expires_at.unix_millis() <= now.unix_millis()
            || self.operation != op
            || self.relay_url != format!("{origin}{}", op.route(self.transfer_id))
            || !origin
                .strip_prefix("https://")
                .is_some_and(super::values::authority)
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

/// Visible task phase, including the two distinct commit states.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Issued but not yet redeemed.
    Pending,
    /// Authorized for the operation. No commit attempt made.
    Streaming,
    /// Server recorded an intent to publish. The result is not yet known.
    Committing,
    /// A write may have published the file. Do not retry or roll it back.
    Uncertain,
    /// Positive evidence of completion.
    Succeeded,
    /// Definitive failure, including an authoritative no-overwrite conflict.
    Failed,
    /// Cancelled before publication could be attempted.
    Cancelled,
}
impl Phase {
    /// No further data may flow. Uncertain still needs evidence.
    pub fn stopped(self) -> bool {
        matches!(
            self,
            Self::Uncertain | Self::Succeeded | Self::Failed | Self::Cancelled
        )
    }
}

/// Safe response for GET /api/v1/transfers/{id}. No ticket or local path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Status {
    /// Persistent task ID.
    pub transfer_id: TransferId,
    /// Original operation.
    #[serde(deserialize_with = "string_enum")]
    pub operation: Operation,
    /// Server's latest authoritative observation.
    #[serde(deserialize_with = "string_enum")]
    pub phase: Phase,
    /// Logical file bytes confirmed, not a commit marker.
    pub confirmed_bytes: ByteCount,
    /// Last accepted report. Zero until the first report.
    pub sequence: SequenceNumber,
    /// An operator may need to resolve an owned temporary file.
    pub cleanup_pending: bool,
}

/// One-use redemption from the assigned Relay only.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Redeem {
    /// Identifier taken from the approved route.
    pub transfer_id: TransferId,
    /// Bound request method and route.
    #[serde(deserialize_with = "string_enum")]
    pub operation: Operation,
    /// Capability received from the client.
    pub ticket: Ticket,
}

/// A single grant bound to the current authenticated instance and generation.
/// Server and Relay must agree on the provisioned root, target, identity,
/// fingerprint and their versions before the Relay dials a destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    /// Exact task ID.
    pub transfer_id: TransferId,
    /// Never shared with a terminal, retry or replacement process.
    pub lease_id: LeaseId,
    /// Duration from the local instant the redemption was sent.
    pub lease_ttl_ms: NonZeroU32,
    /// Authorized device.
    pub device_id: DeviceId,
    /// Current device configuration generation.
    pub device_version: SequenceNumber,
    /// Authorized identity.
    pub identity_id: IdentityId,
    /// Current identity generation.
    pub identity_version: SequenceNumber,
    /// Opaque operator-provisioned root ID, never a filesystem path.
    pub root_ref: String,
    /// Approved operation.
    #[serde(deserialize_with = "string_enum")]
    pub operation: Operation,
    /// Relative to the bound root.
    pub path: Path,
    /// Exact length for uploads, authorized maximum for downloads, zero for list.
    pub max_bytes: ByteCount,
    /// Shared account allocation reference, independent of the task lease.
    pub budget_ref: String,
}

/// Monotonic cumulative report on the assigned control connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// Assigned task.
    pub transfer_id: TransferId,
    /// Its active lease.
    pub lease_id: LeaseId,
    /// Starts at one. A retransmission must be identical.
    pub sequence: SequenceNumber,
    /// Requested transition.
    #[serde(deserialize_with = "string_enum")]
    pub phase: Phase,
    /// Cumulative confirmed content bytes.
    pub confirmed_bytes: ByteCount,
    /// True if the temporary entry may need authorized cleanup.
    pub cleanup_pending: bool,
}

/// Revocation bound to the existing task and lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lease {
    /// Assigned task.
    pub transfer_id: TransferId,
    /// Active lease.
    pub lease_id: LeaseId,
}

/// Renewal request. Its counter is independent of progress reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Renew {
    /// Assigned task.
    pub transfer_id: TransferId,
    /// Active transfer lease.
    pub lease_id: LeaseId,
    /// Strictly ordered from one within this allocation.
    pub renewal_sequence: SequenceNumber,
}

/// Successful renewal, measured from local send time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Renewed {
    /// Task whose expiry may change.
    pub transfer_id: TransferId,
    /// Same lease as in the request.
    pub lease_id: LeaseId,
    /// Exact sequence from the matching request.
    pub renewal_sequence: SequenceNumber,
    /// Remaining duration in milliseconds.
    pub lease_ttl_ms: NonZeroU32,
}

/// No target or user-controlled information is returned on failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Denied {
    /// Task to which the rejection belongs.
    pub transfer_id: TransferId,
}

/// One control message on the transfer-specific authenticated connection.
#[derive(Debug)]
pub struct Message {
    /// Correlation is mandatory except for asynchronous revocations.
    pub request_id: Option<RequestId>,
    /// Typed payload.
    pub body: Body,
}

/// The only kinds a listing may expose. Links are informational only.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    /// Regular file with an exact byte count.
    File,
    /// A child directory.
    Directory,
    /// Symbolic link, never traversed.
    Link,
    /// Socket, FIFO, device or another unsupported entry.
    Other,
}

/// Exact, losslessly represented direct directory entry.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// A single safe, non-empty component.
    pub name: Path,
    /// Observed type without following links.
    #[serde(deserialize_with = "string_enum")]
    pub kind: EntryKind,
    /// Required for regular files and absent for other kinds.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "codec::present"
    )]
    pub bytes: Option<ByteCount>,
}

/// One complete bounded result. Reject oversized or ambiguous directories.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Listing {
    /// Operation being answered.
    pub transfer_id: TransferId,
    /// Distinct direct entries, excluding dot entries and private temporary files.
    #[serde(deserialize_with = "codec::entries")]
    pub entries: Vec<Entry>,
}
