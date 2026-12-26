//! Common WebSocket upgrade constraints after TLS and HTTP parsing.
//!
//! Callers pin endpoints and peers, bound the raw header and request line,
//! validate the standard WebSocket handshake and choose the allowed role.
//! Accepting a request here grants no access to any DN7 operation.

use crate::admission::v1 as admission;
use base64::{Engine, engine::general_purpose::STANDARD};
use http::{Method, Request, Version};

/// Raw byte cap through the terminating CRLF pair on inbound upgrades.
pub const MAX_UPGRADE_BYTES: usize = 8192;
/// Browser terminal endpoint.
pub const TERMINAL_PATH: &str = "/ws/v1/terminal";
/// Server endpoint for Relay terminal control.
pub const CONTROL_PATH: &str = "/relay/v1/control";
/// Separate, one-shot Relay connectivity check.
pub const PREFLIGHT_PATH: &str = "/relay/v1/preflight";
/// Agent enrollment endpoint. It cannot accept registered operations.
pub const ENROLLMENT_PATH: &str = "/agent/v1/enrollment";
/// Registered Agent control endpoint.
pub const AGENT_PATH: &str = "/agent/v1/control";

/// Inbound request policy, selected by the receiving listener.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Peer<'a> {
    /// Mutually authenticated control or standby. No browser headers.
    Machine,
    /// Exact trusted origin. Offered extensions are never negotiated by DN7.
    Browser(&'a str),
}

/// Require a single literal Host and WebSocket nonce. Reject ambient
/// credentials, body framing, alternate protocols and ambiguous destinations.
/// The raw target must also be checked separately before URI normalization.
pub fn valid<T>(req: &Request<T>, host: &str, path: &str, peer: Peer<'_>) -> bool {
    let h = req.headers();
    let uri = req.uri();
    let origin = match peer {
        Peer::Machine if h.contains_key("sec-websocket-extensions") => return false,
        Peer::Machine => None,
        Peer::Browser(origin) if !origin.is_empty() => Some(origin.as_bytes()),
        Peer::Browser(_) => return false,
    };
    req.method() == Method::GET
        && req.version() == Version::HTTP_11
        && uri.scheme().is_none()
        && uri.authority().is_none()
        && uri.query().is_none()
        && uri.path_and_query().is_some_and(|p| p.as_str() == path)
        && admission::negotiate(h, peer == Peer::Machine && admission::supported(path)).is_some()
        && !host.is_empty()
        && h.get_all("host")
            .iter()
            .map(|v| v.as_bytes())
            .eq([host.as_bytes()])
        && h.get_all("origin").iter().map(|v| v.as_bytes()).eq(origin)
        && [
            "connection",
            "upgrade",
            "sec-websocket-key",
            "sec-websocket-version",
        ]
        .iter()
        .all(|name| h.get_all(*name).iter().count() == 1)
        && STANDARD.decode_slice(&h["sec-websocket-key"], &mut [0; 16]) == Ok(16)
        && [
            "authorization",
            "proxy-authorization",
            "cookie",
            "idempotency-key",
            "content-length",
            "transfer-encoding",
            "sec-websocket-protocol",
        ]
        .iter()
        .all(|name| !h.contains_key(*name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;

    const HOST: &str = "relay.example:443";
    const ORIGIN: &str = "https://app.example";
    fn machine() -> Result<Request<()>, http::Error> {
        Request::get(CONTROL_PATH)
            .header("host", HOST)
            .header("connection", "Upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .body(())
    }

    #[test]
    fn admission_header_is_private_to_exact_business_controls()
    -> Result<(), Box<dyn std::error::Error>> {
        const NAME: &str = "x-dn7-admission";
        for path in [
            CONTROL_PATH,
            crate::transfer::v1::CONTROL_PATH,
            AGENT_PATH,
            PREFLIGHT_PATH,
            ENROLLMENT_PATH,
            TERMINAL_PATH,
        ] {
            let mut req = machine()?;
            *req.uri_mut() = path.parse()?;
            assert!(valid(&req, HOST, path, Peer::Machine));
            req.headers_mut()
                .insert(NAME, HeaderValue::from_static("1"));
            assert_eq!(
                valid(&req, HOST, path, Peer::Machine),
                matches!(path, CONTROL_PATH | crate::transfer::v1::CONTROL_PATH)
            );
            req.headers_mut()
                .insert("origin", HeaderValue::from_static(ORIGIN));
            assert!(!valid(&req, HOST, path, Peer::Browser(ORIGIN)));
            req.headers_mut().remove("origin");
            req.headers_mut()
                .append(NAME, HeaderValue::from_static("1"));
            assert!(!valid(&req, HOST, path, Peer::Machine));
            for value in ["", "0", "1, 1", "01", "2"] {
                req.headers_mut()
                    .insert(NAME, HeaderValue::from_static(value));
                assert!(!valid(&req, HOST, path, Peer::Machine));
            }
        }
        Ok(())
    }

    #[test]
    fn origin_and_extension_rules_are_specific_to_the_listener()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut req = machine()?;
        assert!(valid(&req, HOST, CONTROL_PATH, Peer::Machine));
        assert!(!valid(&req, HOST, CONTROL_PATH, Peer::Browser(ORIGIN)));
        req.headers_mut().insert(
            "sec-websocket-extensions",
            HeaderValue::from_static("permessage-deflate"),
        );
        assert!(!valid(&req, HOST, CONTROL_PATH, Peer::Machine));
        req.headers_mut()
            .insert("origin", HeaderValue::from_static(ORIGIN));
        assert!(valid(&req, HOST, CONTROL_PATH, Peer::Browser(ORIGIN)));
        assert!(!valid(
            &req,
            HOST,
            CONTROL_PATH,
            Peer::Browser("https://app.example/")
        ));
        req.headers_mut().remove("sec-websocket-extensions");
        assert!(!valid(&req, HOST, CONTROL_PATH, Peer::Machine));
        req.headers_mut()
            .append("origin", HeaderValue::from_static(ORIGIN));
        assert!(!valid(&req, HOST, CONTROL_PATH, Peer::Browser(ORIGIN)));
        Ok(())
    }

    #[test]
    fn required_headers_and_destination_are_unambiguous() -> Result<(), Box<dyn std::error::Error>>
    {
        let ok = |r: &Request<()>| valid(r, HOST, CONTROL_PATH, Peer::Machine);
        for name in [
            "host",
            "connection",
            "upgrade",
            "sec-websocket-key",
            "sec-websocket-version",
        ] {
            let mut req = machine()?;
            let v = req
                .headers_mut()
                .remove(name)
                .ok_or("required header absent")?;
            assert!(!ok(&req));
            req.headers_mut().append(name, v.clone());
            req.headers_mut().append(name, v);
            assert!(!ok(&req));
        }
        for name in [
            "authorization",
            "proxy-authorization",
            "cookie",
            "idempotency-key",
            "content-length",
            "transfer-encoding",
            "sec-websocket-protocol",
        ] {
            let mut req = machine()?;
            req.headers_mut()
                .insert(name, HeaderValue::from_static("0"));
            assert!(!ok(&req));
        }
        for key in [
            STANDARD.encode([1; 15]),
            STANDARD.encode([1; 17]),
            "invalid".into(),
        ] {
            let mut req = machine()?;
            req.headers_mut().insert("sec-websocket-key", key.parse()?);
            assert!(!ok(&req));
        }
        for target in [
            TERMINAL_PATH,
            AGENT_PATH,
            PREFLIGHT_PATH,
            ENROLLMENT_PATH,
            "/relay/v1/control?",
            "/relay/v1/control?a=b",
            "https://relay.example:443/relay/v1/control",
        ] {
            let mut req = machine()?;
            *req.uri_mut() = target.parse()?;
            assert!(!ok(&req));
        }
        let mut req = machine()?;
        assert!(!valid(&req, "relay.example", CONTROL_PATH, Peer::Machine));
        *req.method_mut() = Method::POST;
        assert!(!ok(&req));
        *req.method_mut() = Method::GET;
        *req.version_mut() = Version::HTTP_10;
        assert!(!ok(&req));
        Ok(())
    }
}
