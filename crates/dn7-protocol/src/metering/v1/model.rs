use super::{
    Error, MAX_LEASE_MS,
    codec::{object_field, optional_object},
};
use dn7_types::{ByteCount, InvalidId, RelayId, RequestId, SequenceNumber, UtcTimestamp};
use serde::{Deserialize, Serialize};
use std::{fmt, num::NonZeroU32, str::FromStr};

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
    InstanceId,
    "Dedicated data-plane instance bound to the authenticated certificate."
);
id!(
    ControlId,
    "Server-issued connection generation. A reconnect cannot inherit it."
);
id!(AllocationId, "Unique, never reused budget share.");
id!(
    TaskId,
    "Terminal session or file transfer identifier in its own namespace."
);

/// The original role, resolved independently by Server.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", try_from = "String")]
pub enum Kind {
    /// Interactive terminal. Both directions are allowed.
    Terminal,
    /// File content acknowledged by the remote SSH service.
    Upload,
    /// File content accepted by the client transport.
    Download,
}
impl TryFrom<String> for Kind {
    type Error = Error;
    fn try_from(x: String) -> Result<Self, Error> {
        match x.as_str() {
            "terminal" => Ok(Self::Terminal),
            "upload" => Ok(Self::Upload),
            "download" => Ok(Self::Download),
            _ => Err(Error::Invalid),
        }
    }
}

/// Authenticated instance requesting a single control generation.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Open {
    /// Logical Relay selected by Server.
    pub relay_id: RelayId,
    /// Unique boot.
    pub instance_id: InstanceId,
}

/// One live, mutually authenticated control generation.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Control {
    /// Logical Relay.
    pub relay_id: RelayId,
    /// Live instance.
    pub instance_id: InstanceId,
    /// Connection identity issued after authentication.
    pub control_id: ControlId,
}

/// One immutable share for an opaque account reference in a UTC month.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    /// Never reused.
    pub allocation_id: AllocationId,
    /// Logical Relay.
    pub relay_id: RelayId,
    /// Current boot.
    pub instance_id: InstanceId,
    /// Generation owning this allocation.
    pub control_id: ControlId,
    /// UTC first of month, expressed as positive Unix seconds.
    pub period: SequenceNumber,
}
impl Scope {
    /// Reconstruct the exact control generation.
    pub fn control(self) -> Control {
        Control {
            relay_id: self.relay_id,
            instance_id: self.instance_id,
            control_id: self.control_id,
        }
    }
    fn month(self) -> Result<String, Error> {
        let ms = i64::try_from(self.period.get())
            .ok()
            .and_then(|s| s.checked_mul(1000))
            .filter(|n| *n > 0)
            .ok_or(Error::Invalid)?;
        let text = UtcTimestamp::from_unix_millis(ms)
            .map_err(|_| Error::Invalid)?
            .to_string();
        if !text.ends_with("-01T00:00:00.000Z") {
            return Err(Error::Invalid);
        }
        Ok(text[..7].to_owned())
    }
    pub(super) fn validate(self) -> Result<(), Error> {
        self.month().map(drop)
    }
}

/// Request for an existing task. Server checks ownership, role, policy
/// revision and task state before associating it with any credit.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Acquire {
    /// Originating connection.
    #[serde(deserialize_with = "object_field")]
    pub control: Control,
    /// Opaque reference in the business grant.
    pub budget_ref: String,
    /// Operation kind.
    pub kind: Kind,
    /// Existing operation.
    pub task_id: TaskId,
}

/// Optional rate after consuming the high-speed share.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overage {
    /// Positive aggregate bit rate.
    pub bps: u32,
    /// Burst, at most one quarter second.
    pub burst_bytes: ByteCount,
}

/// Approved share. Renewing time never refills any byte or burst balance.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Allocation {
    /// Exact owner, generation and period.
    #[serde(deserialize_with = "object_field")]
    pub scope: Scope,
    /// Opaque, bound to one account by Server.
    pub budget_ref: String,
    /// Positive personal policy revision.
    pub plan_revision: SequenceNumber,
    /// Priority in the range one through three.
    pub priority: u8,
    /// Combined uplink and downlink rate, in bits per second.
    pub bps: u32,
    /// Positive aggregate burst in bytes.
    pub burst_bytes: ByteCount,
    /// Total reserved high-speed bytes for the share across all tasks.
    pub high_bytes: ByteCount,
    /// Without explicit permission no excess bytes can flow.
    #[serde(
        default,
        deserialize_with = "optional_object",
        skip_serializing_if = "Option::is_none"
    )]
    pub overage: Option<Overage>,
    /// Server issuance time.
    pub issued_at: UtcTimestamp,
    /// Exclusive absolute deadline, never after the end of the period.
    pub expires_at: UtcTimestamp,
    /// Additional monotonic lifetime measured from sending the request.
    pub ttl_ms: NonZeroU32,
}

/// Attach exactly this approved task to one allocation.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Granted {
    /// Reuse the same rate and byte balances for an existing allocation ID.
    #[serde(deserialize_with = "object_field")]
    pub allocation: Allocation,
    /// Authorized operation.
    pub kind: Kind,
    /// Bound business operation.
    pub task_id: TaskId,
}

/// Immutable billing key. The account is looked up on the authority.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    /// Resource reservation.
    #[serde(deserialize_with = "object_field")]
    pub scope: Scope,
    /// Operation namespace.
    pub kind: Kind,
    /// Session or transfer identifier.
    pub task_id: TaskId,
}

/// A task's cumulative evidence. Unknown bytes are frozen reservations,
/// never a second class of confirmed user charges.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// Authorized task key.
    #[serde(deserialize_with = "object_field")]
    pub task: Task,
    /// Positive sequence, starting at 1.
    pub sequence: SequenceNumber,
    /// Logical upload bytes confirmed by the destination.
    pub up: ByteCount,
    /// Logical bytes written to the client transport.
    pub down: ByteCount,
    /// Confirmed high-speed subset of the two directions.
    pub high: ByteCount,
    /// No new writes after entering final settlement.
    #[serde(rename = "final")]
    pub final_report: bool,
    /// Unproven upload bytes. Zero before the final report.
    pub unknown_up: ByteCount,
    /// Unproven download bytes. Zero before the final report.
    pub unknown_down: ByteCount,
    /// High-speed subset of unproven bytes.
    pub unknown_high: ByteCount,
}

/// Reconcile every task before closing an allocation.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Return {
    /// Exact share and control generation to close.
    #[serde(deserialize_with = "object_field")]
    pub scope: Scope,
    /// Number of distinct tasks with complete final evidence.
    pub task_count: u32,
    /// Sum of confirmed uploads.
    pub up: ByteCount,
    /// Sum of confirmed downloads.
    pub down: ByteCount,
    /// Total confirmed high-speed use.
    pub high: ByteCount,
    /// Unused credit, inclusive of proven unwritten work.
    pub unused_high: ByteCount,
}

/// No internal identifiers or free-form reasons accompany a rejection.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", try_from = "String")]
pub enum Denial {
    /// No current permission.
    Unavailable,
    /// Role, task or policy does not match.
    Forbidden,
    /// Allocation is no longer active.
    Expired,
    /// Inconsistent cumulative evidence.
    Conflict,
    /// No authorized share remains.
    Exhausted,
}
impl TryFrom<String> for Denial {
    type Error = Error;
    fn try_from(x: String) -> Result<Self, Error> {
        match x.as_str() {
            "unavailable" => Ok(Self::Unavailable),
            "forbidden" => Ok(Self::Forbidden),
            "expired" => Ok(Self::Expired),
            "conflict" => Ok(Self::Conflict),
            "exhausted" => Ok(Self::Exhausted),
            _ => Err(Error::Invalid),
        }
    }
}
/// Rejection correlated to a request on this control connection.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Denied {
    /// Original generation.
    #[serde(deserialize_with = "object_field")]
    pub control: Control,
    /// Safe reason.
    pub code: Denial,
}

fn valid_rate(bps: u32, burst: ByteCount) -> bool {
    burst.get() != 0 && burst.get() <= u64::from(bps) / 32
}
pub(super) fn valid_ref(s: &str) -> bool {
    (1..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_graphic())
}
impl Allocation {
    /// Validate intrinsic limits. The authority separately enforces the
    /// sum across active and cooling shares for the same owner.
    pub fn validate(&self) -> Result<(), Error> {
        let month = self.scope.month()?;
        let issued = self.issued_at.unix_millis();
        let end = self.expires_at.unix_millis();
        if self.plan_revision.get() == 0
            || !(1..=3).contains(&self.priority)
            || !valid_ref(&self.budget_ref)
            || !valid_rate(self.bps, self.burst_bytes)
            || self
                .overage
                .is_some_and(|v| v.bps > self.bps || !valid_rate(v.bps, v.burst_bytes))
            || self.ttl_ms.get() > MAX_LEASE_MS
            || end - issued != i64::from(self.ttl_ms.get())
            || !self.issued_at.to_string().starts_with(&month)
            || !UtcTimestamp::from_unix_millis(end - 1)
                .map_err(|_| Error::Invalid)?
                .to_string()
                .starts_with(&month)
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
    /// Compute the hard limit from one accepted response. The caller must
    /// still fence any previous deadline, generation loss or stop event
    /// before installing an extension. Anchor this result at receipt on the
    /// same monotonic clock used to measure the entire request.
    pub fn remaining(
        &self,
        elapsed: std::time::Duration,
        now: UtcTimestamp,
    ) -> Result<std::time::Duration, Error> {
        self.validate()?;
        if now < self.issued_at || now >= self.expires_at {
            return Err(Error::Invalid);
        }
        let absolute = std::time::Duration::from_millis(
            u64::try_from(self.expires_at.unix_millis() - now.unix_millis())
                .map_err(|_| Error::Invalid)?,
        );
        let monotonic = std::time::Duration::from_millis(self.ttl_ms.get().into())
            .checked_sub(elapsed)
            .filter(|value| !value.is_zero())
            .ok_or(Error::Invalid)?;
        Ok(absolute.min(monotonic))
    }

    /// Compare immutable fields before accepting a renewal or attaching a
    /// second task. A grant may not increase any existing balance.
    pub fn same_share(&self, other: &Self) -> bool {
        self.scope == other.scope
            && self.budget_ref == other.budget_ref
            && self.plan_revision == other.plan_revision
            && self.priority == other.priority
            && self.bps == other.bps
            && self.burst_bytes == other.burst_bytes
            && self.high_bytes == other.high_bytes
            && self.overage == other.overage
    }
}
impl Report {
    /// Validate direction constraints, subsets and checked sums independently
    /// of the previously committed state.
    pub fn validate(&self) -> Result<(), Error> {
        self.task.scope.validate()?;
        let up = self.up.get();
        let down = self.down.get();
        let uu = self.unknown_up.get();
        let ud = self.unknown_down.get();
        let total = up.checked_add(down).ok_or(Error::Invalid)?;
        let unknown = uu.checked_add(ud).ok_or(Error::Invalid)?;
        // Always leave a sequence available for closure and reconciliation.
        if self.sequence.get() == 0
            || (self.sequence.get() == u64::MAX && (!self.final_report || unknown != 0))
            || total.checked_add(unknown).is_none()
            || self.high.get() > total
            || self.unknown_high.get() > unknown
            || !self.final_report && unknown != 0
            || self.task.kind == Kind::Upload && (down != 0 || ud != 0)
            || self.task.kind == Kind::Download && (up != 0 || uu != 0)
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}
impl Return {
    /// Validate intrinsic arithmetic. The receiver also checks durable sums,
    /// task count, exact grant, ownership and completed reconciliation.
    pub fn validate(&self) -> Result<(), Error> {
        self.scope.validate()?;
        let total = self
            .up
            .get()
            .checked_add(self.down.get())
            .ok_or(Error::Invalid)?;
        if (self.task_count == 0 && total != 0)
            || self.high.get() > total
            || self
                .high
                .get()
                .checked_add(self.unused_high.get())
                .is_none()
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}
