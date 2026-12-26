//! Optional Relay-to-Server admission for each individual business link.
//! No status conveys identity, extends a grant, or replaces the live link.

use crate::{handshake::CONTROL_PATH, transfer::v1::CONTROL_PATH as FILE_PATH};
use http::HeaderMap;
use std::time::Duration;

/// An opt-in request and exact 101 response echo over the existing pinned TLS channel.
pub const HEADER: &str = "x-dn7-admission";
/// The only recognized offer and response.
pub const VERSION: &str = "1";
/// Send readiness every five seconds while accepting new work.
pub const REFRESH: Duration = Duration::from_secs(5);
/// A last known ready state stops authorizing new admissions at this age.
pub const STALE: Duration = Duration::from_secs(15);

/// Only the terminal and file control channels can opt in.
pub fn supported(path: &str) -> bool {
    matches!(path, CONTROL_PATH | FILE_PATH)
}

/// A missing header is legacy mode. Reject unsolicited, malformed or
/// repeated values. For responses, the caller must have made an offer.
pub fn negotiate(headers: &HeaderMap, allowed: bool) -> Option<bool> {
    let mut values = headers.get_all(HEADER).iter();
    match values.next() {
        None => Some(false),
        Some(value)
            if allowed && value.as_bytes() == VERSION.as_bytes() && values.next().is_none() =>
        {
            Some(true)
        }
        _ => None,
    }
}

/// A single channel can stop accepting work without losing its grants.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    /// New work is subject to all normal authorization and resource checks.
    Ready,
    /// No new work for the rest of this authenticated channel generation.
    Stopped,
}

const READY: &str = r#"{"type":"admission.v1","state":"ready"}"#;
const STOPPED: &str = r#"{"type":"admission.v1","state":"stopped"}"#;

impl State {
    /// One fixed text frame. No IDs, clocks or free-form metadata cross the wire.
    pub const fn wire(self) -> &'static str {
        match self {
            Self::Ready => READY,
            Self::Stopped => STOPPED,
        }
    }

    /// Match only canonical status frames. All other text after the first
    /// frame must go through the original role's strict decoder.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            READY => Some(Self::Ready),
            STOPPED => Some(Self::Stopped),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;

    #[test]
    fn response_requires_offer_and_exactly_one_supported_echo() {
        let mut headers = HeaderMap::new();
        for offered in [true, false] {
            assert_eq!(negotiate(&headers, offered), Some(false));
        }
        headers.insert(HEADER, HeaderValue::from_static("1"));
        assert_eq!(negotiate(&headers, true), Some(true));
        assert_eq!(negotiate(&headers, false), None);
        headers.append("X-DN7-Admission", HeaderValue::from_static("1"));
        assert_eq!(negotiate(&headers, true), None);
        for value in ["01", "1,1", "v1", "2", ""] {
            headers.insert(HEADER, HeaderValue::from_static(value));
            assert_eq!(negotiate(&headers, true), None);
        }
    }

    #[test]
    fn only_two_canonical_status_frames_are_recognized() {
        for (state, wire) in [
            (State::Ready, r#"{"type":"admission.v1","state":"ready"}"#),
            (
                State::Stopped,
                r#"{"type":"admission.v1","state":"stopped"}"#,
            ),
        ] {
            assert_eq!(state.wire(), wire);
            assert_eq!(State::parse(wire), Some(state));
            assert_eq!(State::parse(&format!("{wire}\n")), None);
        }
        for text in [
            "",
            "{}",
            "ready",
            r#"{"type":"admission.v2","state":"ready"}"#,
            r#"{"type":"admission.v1","state":"Ready"}"#,
            r#"{"type":"admission.v1","state":"ready","id":0}"#,
            r#"{"type":"admission.v1","state":"stopped","state":"ready"}"#,
            r#"{"state":"ready","type":"admission.v1"}"#,
        ] {
            assert_eq!(State::parse(text), None);
        }
        assert_eq!(STALE, REFRESH * 3);
    }
}
