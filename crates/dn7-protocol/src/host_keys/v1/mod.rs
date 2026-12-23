//! Host key review for the browser-facing control plane. Wire validity does
//! not grant access. The service must match the authenticated account, asset
//! versions, active enrollment and optimistic concurrency precondition.
mod codec;

use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
pub use codec::{decode_decision, decode_review, encode_decision, encode_review};
use dn7_types::{DeviceId, IdentityId};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use thiserror::Error;

/// Maximum JSON entity size in UTF-8 bytes.
pub const MAX_BYTES: usize = 4096;
/// Largest exact integer interoperable with JavaScript.
pub const MAX_VERSION: u64 = (1 << 53) - 1;

/// Redacted diagnostics. Never include hostnames, user data or keys.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub enum Error {
    /// Body exceeds the protocol limit.
    #[error("oversized host key message")]
    Oversize,
    /// The record cannot be used.
    #[error("invalid host key message")]
    Invalid,
    /// The client reviewed another revision or another binding.
    #[error("stale host key review")]
    Stale,
    /// The requested transition is invalid in this state.
    #[error("invalid host key transition")]
    Conflict,
    /// A revision cannot be reused or silently wrapped.
    #[error("host key revision exhausted")]
    Exhausted,
}

/// Exact enrollment reviewed by the owner. Neither user credentials nor
/// permission to dial an address are part of this object.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    /// Current immutable device identifier.
    pub device_id: DeviceId,
    /// Current device revision.
    pub device_version: u64,
    /// Authorized login identity reference.
    pub identity_id: IdentityId,
    /// Current identity revision.
    pub identity_version: u64,
    /// Canonical IP literal or lowercase ASCII DNS name.
    pub host: String,
    /// Nonzero SSH port.
    pub port: u16,
    /// Exact SSH host public key algorithm.
    pub algorithm: String,
    /// SHA256 prefix and a canonical, unpadded 32-byte standard Base64 digest.
    pub fingerprint: String,
}

fn canonical_host(host: &str) -> bool {
    if let Ok(address) = host.parse::<IpAddr>() {
        return address.to_string() == host;
    }
    let last = host.rsplit('.').next().unwrap_or_default();
    !last.bytes().all(|c| c.is_ascii_digit())
        && !last
            .strip_prefix("0x")
            .is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
        && host.len() <= 253
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        && idna::domain_to_ascii_cow(host.as_bytes(), idna::AsciiDenyList::URL)
            .is_ok_and(|ascii| ascii == host)
}

impl Target {
    /// Validate the profile independently of deployment-specific address policy.
    pub fn validate(&self) -> Result<(), Error> {
        let versions = 1..=MAX_VERSION;
        if !versions.contains(&self.device_version)
            || !versions.contains(&self.identity_version)
            || !canonical_host(&self.host)
            || self.port == 0
            || self.algorithm != "ssh-ed25519"
            || !self.fingerprint.strip_prefix("SHA256:").is_some_and(|s| {
                s.len() == 43 && STANDARD_NO_PAD.decode(s).is_ok_and(|v| v.len() == 32)
            })
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

/// Explicit user intent. Confirmation never starts a connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// The owner compared the complete fingerprint using an independent source.
    Confirm,
    /// The owner requests that authority for this device end.
    Revoke,
}

/// Body of an authenticated conditional update.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Decision {
    /// Desired transition.
    pub action: Action,
    /// Must match the entire current profile.
    pub target: Target,
}

/// Review state. Only an exact match in the trusted state passes this gate.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// No current confirmation.
    Pending,
    /// A previously accepted profile differs from this one.
    Changed,
    /// The current profile was confirmed explicitly.
    Trusted,
    /// The owner withdrew confirmation.
    Revoked,
}

/// One device's durable review. Preserve the latest accepted profile when
/// multiple new proposals arrive before the owner makes a decision.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Review {
    /// Positive, monotonic, scoped to this device.
    pub version: u64,
    /// Current decision.
    pub state: State,
    /// Enrolled profile shown to the user.
    pub target: Target,
    /// Present only when the user needs to compare a previous profile.
    pub previous: Option<Target>,
}

impl Review {
    /// Initialize an operator proposal without granting access.
    pub fn pending(target: Target) -> Result<Self, Error> {
        target.validate()?;
        Ok(Self {
            version: 1,
            state: State::Pending,
            target,
            previous: None,
        })
    }

    /// Validate cross-field invariants on load and before serialization.
    pub fn validate(&self) -> Result<(), Error> {
        self.target.validate()?;
        if !(1..=MAX_VERSION).contains(&self.version)
            || self.previous.is_some() != (self.state == State::Changed)
        {
            return Err(Error::Invalid);
        }
        if let Some(prior) = &self.previous {
            prior.validate()?;
            if prior.device_id != self.target.device_id || prior == &self.target {
                return Err(Error::Invalid);
            }
        }
        Ok(())
    }

    fn next(&self) -> Result<u64, Error> {
        (self.version < MAX_VERSION)
            .then(|| self.version + 1)
            .ok_or(Error::Exhausted)
    }

    /// Refresh an operator proposal. Even reverting a pending change to the
    /// old profile requires a new explicit decision. Identical restarts are inert.
    pub fn reconcile(&self, target: Target) -> Result<Self, Error> {
        self.validate()?;
        target.validate()?;
        if target.device_id != self.target.device_id {
            return Err(Error::Invalid);
        }
        if target == self.target {
            return Ok(self.clone());
        }
        let previous = match self.state {
            State::Trusted | State::Revoked => Some(self.target.clone()),
            State::Changed => self.previous.clone(),
            State::Pending => None,
        }
        .filter(|p| p != &target);
        Ok(Self {
            version: self.next()?,
            state: if previous.is_some() {
                State::Changed
            } else {
                State::Pending
            },
            target,
            previous,
        })
    }

    /// Compare the version and full profile before constructing a new state.
    /// Callers must commit this update and retire affected authority atomically.
    pub fn decide(&self, version: u64, decision: &Decision) -> Result<Self, Error> {
        self.validate()?;
        decision.target.validate()?;
        if self.version != version || self.target != decision.target {
            return Err(Error::Stale);
        }
        let state = match (self.state, decision.action) {
            (State::Trusted, Action::Revoke) => State::Revoked,
            (State::Pending | State::Changed | State::Revoked, Action::Confirm) => State::Trusted,
            _ => return Err(Error::Conflict),
        };
        Ok(Self {
            version: self.next()?,
            state,
            target: self.target.clone(),
            previous: None,
        })
    }
}
