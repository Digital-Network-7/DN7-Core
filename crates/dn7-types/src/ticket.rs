use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

/// A session ticket must contain a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("expected a nonempty session ticket")]
pub struct InvalidTicket;

/// An opaque ticket. Only the issuing service can decide whether it is valid.
///
/// Debug formatting is redacted. Serialization and [Self::expose_secret]
/// deliberately reveal the original wire value. Never log either one.
#[derive(Serialize)]
#[serde(transparent)]
pub struct SessionTicket(Box<str>);

impl SessionTicket {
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
        if text.is_empty() {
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
