//! Relay ↔ Server messages on the authenticated control connection.
//!
//! The transport supplies the Relay instance identity. Never accept a target
//! or an authorization policy from the terminal connection.

use std::num::{NonZeroU16, NonZeroU32};

use dn7_types::{
    DeviceId, IdentityId, SequenceNumber, SessionId, SessionLeaseId, SessionTicket, TerminalSize,
};
use serde::{Deserialize, Serialize};

use super::{
    CodecError, Correlated, Failure, Purpose, Reason, codec, http::valid_host, kind,
    session::SessionState,
};

/// Redeem once under a fresh control request ID.
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Redeem {
    /// Session presented during attach.
    pub session_id: SessionId,
    /// The original opaque ticket.
    pub ticket: SessionTicket,
}

/// Only public SSH targets are supported in M1. Check the resolved address
/// against the deployment's egress policy before connecting.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    /// An SSH endpoint chosen by the Server.
    PublicSsh {
        /// DNS name or IP literal, without user information.
        #[cfg_attr(
            feature = "schema",
            schemars(schema_with = "super::schema::target_host")
        )]
        host: String,
        /// TCP port.
        #[cfg_attr(feature = "schema", schemars(range(min = 1, max = u16::MAX)))]
        port: NonZeroU16,
    },
}

/// An unknown key allows observation only. A pinned key must still be checked
/// by the SSH implementation before requesting any credentials.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HostKeyPolicy {
    /// Report a fingerprint and end this attempt without authenticating.
    Unknown {},
    /// Compare against the key approved for this configuration.
    Pinned {
        /// SSH host key algorithm.
        #[cfg_attr(feature = "schema", schemars(pattern(r"^[!-~]+$")))]
        algorithm: String,
        /// Expected fingerprint supplied by the Server.
        #[cfg_attr(feature = "schema", schemars(pattern(r"^[!-~]+$")))]
        fingerprint: String,
    },
}

/// Result of one successful exchange. All fields come from the Server.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Accepted {
    /// Session to which this authorization is bound.
    pub session_id: SessionId,
    /// Saved target.
    pub device_id: DeviceId,
    /// Identity reference, never login credentials.
    pub identity_id: IdentityId,
    /// Scope of this authorization.
    #[serde(deserialize_with = "codec::string_enum")]
    pub purpose: Purpose,
    /// Authorized endpoint.
    #[serde(deserialize_with = "codec::tagged_object")]
    pub target: Target,
    /// Version of the saved target.
    pub config_version: SequenceNumber,
    /// Required initial dimensions for PTY creation.
    pub terminal: TerminalSize,
    /// Server-approved host key check.
    #[serde(deserialize_with = "codec::tagged_object")]
    pub host_key_policy: HostKeyPolicy,
    /// Session authorization, independent of the shared budget.
    pub session_lease_id: SessionLeaseId,
    /// Validity measured conservatively from the redemption request.
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = u32::MAX)))]
    pub lease_ttl_ms: NonZeroU32,
    /// Reference to an application-managed account budget.
    #[cfg_attr(feature = "schema", schemars(pattern(r"^[!-~]+$")))]
    pub budget_ref: String,
}

impl Accepted {
    fn check(&self) -> Result<(), CodecError> {
        let Target::PublicSsh { host, .. } = &self.target;
        let token = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic());
        if !valid_host(host) || !token(&self.budget_ref) {
            return Err(CodecError::InvalidMessage);
        }
        if let HostKeyPolicy::Pinned {
            algorithm,
            fingerprint,
        } = &self.host_key_policy
            && (!token(algorithm) || !token(fingerprint))
        {
            return Err(CodecError::InvalidMessage);
        }
        Ok(())
    }
}

/// Session progress and the Server's corresponding acknowledgment.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Progress {
    /// Terminal session.
    pub session_id: SessionId,
    /// Current authorization.
    pub session_lease_id: SessionLeaseId,
    /// State reported after redemption.
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "super::schema::progress_state")
    )]
    pub state: SessionState,
    /// Monotonic report sequence.
    pub seq: SequenceNumber,
}

impl Progress {
    pub(super) const REPORTABLE_STATES: &[SessionState] = &[
        SessionState::Connecting,
        SessionState::Ready,
        SessionState::Closing,
        SessionState::Closed,
        SessionState::Failed,
    ];

    fn check(&self) -> Result<(), CodecError> {
        if !Self::REPORTABLE_STATES.contains(&self.state) {
            return Err(CodecError::InvalidMessage);
        }
        Ok(())
    }
}

/// A request to extend an existing grant.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Renew {
    /// Terminal session.
    pub session_id: SessionId,
    /// Current authorization.
    pub session_lease_id: SessionLeaseId,
    /// Monotonic renewal sequence.
    pub renew_seq: SequenceNumber,
}

/// One renewal acknowledgment.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Renewed {
    /// Terminal session.
    pub session_id: SessionId,
    /// Current authorization.
    pub session_lease_id: SessionLeaseId,
    /// Echo of the renewal sequence.
    pub renew_seq: SequenceNumber,
    /// Remaining duration in milliseconds.
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = u32::MAX)))]
    pub lease_ttl_ms: NonZeroU32,
}

/// Unsolicited cancellation of an active grant.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Revoked {
    /// Terminal session.
    pub session_id: SessionId,
    /// Authorization to stop.
    pub session_lease_id: SessionLeaseId,
    /// Machine-readable reason.
    #[serde(deserialize_with = "codec::string_enum")]
    pub reason: Reason,
}

/// Relay-originated messages for the Server.
#[derive(Debug)]
pub enum RelayMessage {
    /// Exchange an attached ticket.
    Redeem(Correlated<Redeem>),
    /// Report state changes.
    Progress(Correlated<Progress>),
    /// Request a lease extension.
    Renew(Correlated<Renew>),
}

/// Server-originated control messages.
#[derive(Debug, PartialEq, Eq)]
pub enum ServerMessage {
    /// A successful ticket exchange.
    Accepted(Box<Correlated<Accepted>>),
    /// An acknowledged progress report.
    Progressed(Correlated<Progress>),
    /// An approved renewal.
    Renewed(Correlated<Renewed>),
    /// Immediately stop this grant.
    Revoked(Revoked),
    /// An error, including denial of a request.
    Error(Failure),
}

/// Decode a control message from an authenticated Relay.
pub fn decode_relay(bytes: &[u8]) -> Result<RelayMessage, CodecError> {
    let f = codec::Frame::parse(bytes)?;
    match f.kind.as_str() {
        kind::GRANT_REDEEM => Ok(RelayMessage::Redeem(f.correlated()?)),
        kind::SESSION_PROGRESS => {
            let msg = f.correlated::<Progress>()?;
            msg.payload.check()?;
            Ok(RelayMessage::Progress(msg))
        }
        kind::LEASE_RENEW => Ok(RelayMessage::Renew(f.correlated()?)),
        _ => Err(CodecError::UnexpectedType),
    }
}

/// Encode an outgoing Relay control message.
pub fn encode_relay(message: &RelayMessage) -> Result<Vec<u8>, CodecError> {
    match message {
        RelayMessage::Redeem(v) => codec::correlated(kind::GRANT_REDEEM, v),
        RelayMessage::Progress(v) => {
            v.payload.check()?;
            codec::correlated(kind::SESSION_PROGRESS, v)
        }
        RelayMessage::Renew(v) => codec::correlated(kind::LEASE_RENEW, v),
    }
}

/// Decode a control message from the Server.
pub fn decode_server(bytes: &[u8]) -> Result<ServerMessage, CodecError> {
    let f = codec::Frame::parse(bytes)?;
    match f.kind.as_str() {
        kind::GRANT_ACCEPTED => {
            let msg = f.correlated::<Accepted>()?;
            msg.payload.check()?;
            Ok(ServerMessage::Accepted(Box::new(msg)))
        }
        kind::SESSION_PROGRESSED => {
            let msg = f.correlated::<Progress>()?;
            msg.payload.check()?;
            Ok(ServerMessage::Progressed(msg))
        }
        kind::LEASE_RENEWED => Ok(ServerMessage::Renewed(f.correlated()?)),
        kind::LEASE_REVOKED => Ok(ServerMessage::Revoked(f.event()?)),
        kind::ERROR => Ok(ServerMessage::Error(f.failure()?)),
        _ => Err(CodecError::UnexpectedType),
    }
}

/// Encode an outgoing Server control message.
pub fn encode_server(message: &ServerMessage) -> Result<Vec<u8>, CodecError> {
    match message {
        ServerMessage::Accepted(v) => {
            v.payload.check()?;
            codec::correlated(kind::GRANT_ACCEPTED, v)
        }
        ServerMessage::Progressed(v) => {
            v.payload.check()?;
            codec::correlated(kind::SESSION_PROGRESSED, v)
        }
        ServerMessage::Renewed(v) => codec::correlated(kind::LEASE_RENEWED, v),
        ServerMessage::Revoked(v) => codec::event(kind::LEASE_REVOKED, v),
        ServerMessage::Error(v) => codec::failure(v),
    }
}
