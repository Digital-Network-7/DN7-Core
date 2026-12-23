use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

/// A session ticket must be nonempty and fit in every ticket-bearing message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("invalid session ticket length")]
pub struct InvalidTicket;

/// An opaque ticket. Only the issuing service can decide whether it is valid.
///
/// Debug formatting is redacted. Serialization and [Self::expose_secret]
/// deliberately reveal the original wire value. Never log either one.
#[derive(Serialize)]
#[serde(transparent)]
pub struct SessionTicket(Box<str>);

impl SessionTicket {
    /// Maximum UTF-8 bytes for the compact JSON string, including quotes.
    /// This leaves room for the HTTP, attach and redemption envelopes.
    pub const MAX_JSON_BYTES: usize = 4096;

    /// Returns the raw ticket for exchange with the issuing service.
    pub fn expose_secret(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SessionTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionTicket([REDACTED])")
    }
}

impl FromStr for SessionTicket {
    type Err = InvalidTicket;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.is_empty() || text.len() > Self::MAX_JSON_BYTES - 2 {
            return Err(InvalidTicket);
        }
        // Count compact JSON escapes without allocating another secret buffer.
        // The raw byte check above bounds this sum even for all-control input.
        let bytes = text
            .bytes()
            .map(|b| match b {
                b'"' | b'\\' | b'\x08' | b'\t' | b'\n' | b'\x0c' | b'\r' => 2,
                0..=0x1f => 6,
                _ => 1,
            })
            .sum::<usize>();
        if bytes + 2 > Self::MAX_JSON_BYTES {
            return Err(InvalidTicket);
        }
        Ok(Self(text.into()))
    }
}

impl<'de> Deserialize<'de> for SessionTicket {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        crate::text::deserialize(deserializer, "a session ticket")
            .map_err(|_| serde::de::Error::custom("invalid session ticket"))
    }
}
