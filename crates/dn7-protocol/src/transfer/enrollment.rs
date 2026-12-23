//! Reproducible file scope references for independently provisioned roles.
//!
//! These hashes detect mismatched configuration. They are public identifiers,
//! not credentials, signatures or proof that a store is trustworthy. Only a
//! trusted provisioning process may approve either role. Runtime authorization,
//! transport authentication, owner checks and target confinement still apply.

use super::v1::Operation;
use crate::types::{ByteCount, DeviceId, IdentityId, RelayId, RequestId};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::net::SocketAddr;

/// A malformed scope or a mismatch between the provisioned and expected values.
/// No raw field, identifier, file path or fingerprint is included in the error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("invalid file enrollment")]
pub struct InvalidScope;

/// Values approved independently by Server and Relay. No private key, ticket,
/// file name or owner credential enters the reference.
#[derive(Clone)]
pub struct Binding<'a> {
    /// Logical Relay selected by the authority.
    pub relay_id: RelayId,
    /// Single-use instance of the file role.
    pub instance_id: &'a str,
    /// Explicit HTTPS data endpoint including the port.
    pub data: SocketAddr,
    /// Explicit mTLS control endpoint including the port.
    pub control: SocketAddr,
    /// Exact authorized web origin.
    pub origin: &'a str,
    /// Approved inventory record.
    pub device_id: DeviceId,
    /// Current inventory revision.
    pub device_version: u64,
    /// Approved SSH identity.
    pub identity_id: IdentityId,
    /// Current identity revision.
    pub identity_version: u64,
    /// Canonical target address.
    pub host: &'a str,
    /// Approved port.
    pub port: u16,
    /// Exact SSH login name.
    pub username: &'a str,
    /// Exact identity kind from inventory.
    pub kind: &'a str,
    /// Host key algorithm.
    pub algorithm: &'a str,
    /// Host key fingerprint string including the algorithm prefix.
    pub fingerprint: &'a str,
    /// Corresponding opaque account allocation.
    pub budget_ref: &'a str,
    /// Distinct authorized operations in any order.
    pub operations: &'a [Operation],
    /// Enrollment ceiling, independent of any individual file length.
    pub max_bytes: ByteCount,
}

fn digest(input: impl Serialize) -> Result<String, InvalidScope> {
    let bytes = serde_json::to_vec(&input).map_err(|_| InvalidScope)?;
    Ok(URL_SAFE_NO_PAD.encode(Sha256::digest(bytes)))
}

impl Binding<'_> {
    fn reference_for(&self, local: &str) -> Result<String, InvalidScope> {
        if self.instance_id.parse::<RequestId>().is_err()
            || self.data.port() == 0
            || self.control.port() == 0
            || self.data == self.control
            || self.device_version == 0
            || self.identity_version == 0
            || self.port == 0
            || [
                self.origin,
                self.host,
                self.username,
                self.kind,
                self.algorithm,
                self.fingerprint,
                self.budget_ref,
            ]
            .iter()
            .any(|v| v.is_empty() || v.len() > 1024 || v.chars().any(char::is_control))
            || !(1..=3).contains(&self.operations.len())
        {
            return Err(InvalidScope);
        }
        let mut mask = 0u8;
        for op in self.operations {
            let bit = match op {
                Operation::List => 1,
                Operation::Download => 2,
                Operation::Upload => 4,
            };
            if mask & bit != 0 {
                return Err(InvalidScope);
            }
            mask |= bit;
        }
        // Arrays, explicit version labels, decimal strings for wide integers
        // and UTF-8 without normalization keep non-Rust provisioning reproducible.
        let common = digest((
            "dn7.file.binding.v1",
            (
                self.relay_id,
                self.instance_id,
                self.data.to_string(),
                self.control.to_string(),
                self.origin,
            ),
            (
                self.device_id,
                self.device_version.to_string(),
                self.identity_id,
                self.identity_version.to_string(),
            ),
            (
                self.host,
                self.port.to_string(),
                self.username,
                self.kind,
                self.algorithm,
                self.fingerprint,
            ),
            (self.budget_ref, mask, self.max_bytes.get().to_string()),
            local,
        ))?;
        Ok(format!("f1.{local}.{common}"))
    }

    /// Derive the expected `root_ref` from the trusted local snapshot. Use
    /// the exact SSH public key line stored in the enrollment, without a newline.
    /// A digest does not conceal guessable directory names.
    pub fn reference(&self, root: &str, public_key: &str) -> Result<String, InvalidScope> {
        if !root.starts_with('/')
            || root.len() > 2048
            || root.chars().any(char::is_control)
            || (root != "/"
                && root[1..]
                    .split('/')
                    .any(|part| matches!(part, "" | "." | "..")))
            || public_key.is_empty()
            || public_key.len() > 8192
            || public_key.chars().any(char::is_control)
        {
            return Err(InvalidScope);
        }
        let local = digest(("dn7.file.local.v1", root, public_key))?;
        self.reference_for(&local)
    }

    /// Verify the authority's configuration without sending the absolute root
    /// or SSH public key to Server. The Relay must independently derive the
    /// full reference with [Self::reference] and compare the actual grant.
    pub fn verify_authority(&self, reference: &str) -> Result<(), InvalidScope> {
        let (_, rest) = reference
            .split_once('.')
            .filter(|(prefix, _)| *prefix == "f1")
            .ok_or(InvalidScope)?;
        let (local, common) = rest.split_once('.').ok_or(InvalidScope)?;
        if local.len() != 43
            || common.len() != 43
            || URL_SAFE_NO_PAD
                .decode(local)
                .map_err(|_| InvalidScope)?
                .len()
                != 32
            || self.reference_for(local)? != reference
        {
            return Err(InvalidScope);
        }
        Ok(())
    }
}
