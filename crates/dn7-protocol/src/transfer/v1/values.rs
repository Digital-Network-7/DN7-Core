use super::{Error, Operation};
use dn7_types::RequestId;
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

macro_rules! id {
    ($name:ident,$doc:literal) => {
        #[doc=$doc]
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(RequestId);
        impl $name {
            /// Borrow the canonical RFC 4122 UUIDv4.
            pub fn value(self) -> RequestId {
                self.0
            }
        }
        impl FromStr for $name {
            type Err = Error;
            fn from_str(s: &str) -> Result<Self, Error> {
                s.parse().map(Self).map_err(|_| Error::Invalid)
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}
id!(
    TransferId,
    "A single file task. A task ID conveys no authority."
);
id!(
    LeaseId,
    "The lease of one transferred task on one authenticated connection."
);

/// An opaque, separately namespaced 32-byte capability. Authentication,
/// expiry and atomically consuming this value are the issuer's responsibility.
#[derive(Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Ticket(String);
impl Ticket {
    /// Expose only for the redacted Authorization header or mTLS redemption.
    pub fn expose(&self) -> &str {
        &self.0
    }
    /// Parse a single HTTP field value. Reject duplicate headers upstream.
    pub fn from_header(header: &str) -> Result<Self, Error> {
        let secret = header.strip_prefix("Bearer ").ok_or(Error::Invalid)?;
        secret.parse()
    }
}
impl TryFrom<String> for Ticket {
    type Error = Error;
    fn try_from(value: String) -> Result<Self, Error> {
        let raw = value.strip_prefix("dn7f1_").ok_or(Error::Invalid)?;
        if raw.len() != 43
            || !raw
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || !b"AEIMQUYcgkosw048".contains(&raw.as_bytes()[42])
        {
            return Err(Error::Invalid);
        }
        Ok(Self(value))
    }
}
impl FromStr for Ticket {
    type Err = Error;
    fn from_str(value: &str) -> Result<Self, Error> {
        if value.len() != 49 {
            return Err(Error::Invalid);
        }
        value.to_owned().try_into()
    }
}
impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ticket([REDACTED])")
    }
}

/// An exact UTF-8 path relative to an operator-confined root. Empty denotes
/// the root listing. No URL decoding, separator conversion or normalization.
#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Path(String);
impl Path {
    /// Preserve the spelling of the remote name, including percent signs.
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// Return the validated components with an empty iterator for the root.
    pub fn parts(&self) -> impl Iterator<Item = &str> {
        self.0.split('/').filter(|s| !s.is_empty())
    }
    /// A listing may target the root. File operations need a final name.
    pub fn permits(&self, op: Operation) -> bool {
        op == Operation::List || !self.0.is_empty()
    }
}
impl fmt::Debug for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Path([REDACTED])")
    }
}
impl TryFrom<String> for Path {
    type Error = Error;
    fn try_from(s: String) -> Result<Self, Error> {
        if s.len() > 1024
            || s.contains('\\')
            || s.chars().any(|c| {
                c.is_control()
                    || matches!(c,
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
            })
        {
            return Err(Error::Invalid);
        }
        if !s.is_empty() {
            for (i, part) in s.split('/').enumerate() {
                if i >= 32
                    || part.len() > 255
                    || matches!(part, "" | "." | "..")
                    || part.starts_with(".dn7-upload-")
                {
                    return Err(Error::Invalid);
                }
            }
        }
        Ok(Self(s))
    }
}
impl FromStr for Path {
    type Err = Error;
    fn from_str(value: &str) -> Result<Self, Error> {
        if value.len() > 1024 {
            return Err(Error::Invalid);
        }
        value.to_owned().try_into()
    }
}

/// Canonical lower-case DNS A-labels, IPv4 literals or bracketed IPv6.
/// Exact deployment allowlisting is still mandatory before any network use.
pub(super) fn authority(raw: &str) -> bool {
    let Ok(parsed) = raw.parse::<http::uri::Authority>() else {
        return false;
    };
    let host = parsed.host();
    let Some(port) = raw.strip_prefix(host) else {
        return false;
    };
    if !port.is_empty() {
        let Some(suffix) = port.strip_prefix(':') else {
            return false;
        };
        if !suffix
            .parse::<std::num::NonZeroU16>()
            .is_ok_and(|p| p.to_string() == suffix && p.get() != 443)
        {
            return false;
        }
    }
    if let Some(v6) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return v6
            .parse::<std::net::Ipv6Addr>()
            .is_ok_and(|ip| ip.to_string() == v6 && ip.to_ipv4_mapped().is_none());
    }
    if let Ok(v4) = host.parse::<std::net::Ipv4Addr>() {
        return v4.to_string() == host;
    }
    let last = host.rsplit('.').next().unwrap_or("");
    !last.is_empty()
        && !last.bytes().all(|c| c.is_ascii_digit())
        && !last
            .strip_prefix("0x")
            .is_some_and(|n| n.bytes().all(|c| c.is_ascii_hexdigit()))
        && host.is_ascii()
        && idna::domain_to_ascii_strict(host).is_ok_and(|s| s == host)
}
