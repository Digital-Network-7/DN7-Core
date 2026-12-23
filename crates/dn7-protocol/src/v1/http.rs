//! HTTP bodies for terminal setup. Authentication and Idempotency-Key are
//! handled by the application and must never be forwarded to the Relay.

use super::{CodecError, Purpose, codec};
use dn7_types::{DeviceId, IdentityId, SessionId, SessionTicket, TerminalSize, UtcTimestamp};
use serde::{Deserialize, Serialize};

/// POST body for a new terminal.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct CreateSession {
    /// Saved device reference. The client cannot supply a target address.
    pub device_id: DeviceId,
    /// Reference to an identity authorized by the Server.
    pub identity_id: IdentityId,
    /// Operation being requested.
    #[serde(deserialize_with = "codec::string_enum")]
    pub purpose: Purpose,
    /// Initial PTY dimensions.
    pub terminal: TerminalSize,
}

/// Successful HTTP response. Never log its serialized representation.
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Issued {
    /// New terminal connection identifier.
    pub session_id: SessionId,
    /// Trusted Server assignment. The application checks the deployment allowlist.
    #[cfg_attr(feature = "schema", schemars(schema_with = "super::schema::relay_url"))]
    pub relay_url: String,
    /// Presented only as part of session.attach.
    pub ticket: SessionTicket,
    /// Ticket expiry, independent of a subsequently granted session lease.
    pub expires_at: UtcTimestamp,
}

impl Issued {
    fn check(&self) -> Result<(), CodecError> {
        let url = self.relay_url.as_str();
        let authority = url
            .strip_prefix("wss://")
            .and_then(|s| s.strip_suffix("/ws/v1/terminal"))
            .ok_or(CodecError::InvalidMessage)?;
        let addr = authority
            .parse::<::http::uri::Authority>()
            .map_err(|_| CodecError::InvalidMessage)?;
        let host = addr.host();
        let suffix = authority
            .strip_prefix(host)
            .ok_or(CodecError::InvalidMessage)?;
        let host_ok = match host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            Some(ip) => ip.parse::<std::net::Ipv6Addr>().is_ok(),
            None => valid_host(host),
        };
        // Check the literal spelling too. Parsing a u16 permits a leading '+'.
        let port_ok = suffix.is_empty()
            || suffix.strip_prefix(':').is_some_and(|port| {
                port.bytes().all(|b| b.is_ascii_digit())
                    && port.parse::<std::num::NonZeroU16>().is_ok()
            });
        if authority.contains(['@', '%']) || !host_ok || !port_ok {
            return Err(CodecError::InvalidMessage);
        }
        Ok(())
    }
}

// This is only a syntax check. DNS results and permitted destinations belong
// to the connecting application, even when the host is already an IP address.
pub(super) fn valid_host(host: &str) -> bool {
    if host.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    // URL parsers treat a numeric final label as an IPv4 candidate. Never
    // reinterpret a malformed or abbreviated IP address as a DNS name.
    let last = host.rsplit_once('.').map_or(host, |(_, label)| label);
    if last.bytes().all(|b| b.is_ascii_digit())
        || last
            .strip_prefix("0x")
            .or_else(|| last.strip_prefix("0X"))
            .is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return false;
    }
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        // Validate xn-- labels with the URL Standard's IDNA rules only after
        // checking the raw ASCII spelling. Keep the original case on the wire.
        && idna::domain_to_ascii_cow(host.as_bytes(), idna::AsciiDenyList::URL)
            .is_ok_and(|ascii| ascii.eq_ignore_ascii_case(host))
}

/// Decode a session request body.
pub fn decode_request(bytes: &[u8]) -> Result<CreateSession, CodecError> {
    codec::object(bytes)
}

/// Encode a session request body.
pub fn encode_request(request: &CreateSession) -> Result<Vec<u8>, CodecError> {
    codec::encode(request)
}

/// Decode the response and check the terminal endpoint format.
pub fn decode_issued(bytes: &[u8]) -> Result<Issued, CodecError> {
    let issued: Issued = codec::object(bytes)?;
    issued.check()?;
    Ok(issued)
}

/// Encode a successful session response.
pub fn encode_issued(issued: &Issued) -> Result<Vec<u8>, CodecError> {
    issued.check()?;
    codec::encode(issued)
}
