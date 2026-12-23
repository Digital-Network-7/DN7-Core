use std::{fmt, str::FromStr};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

/// A timestamp could not be represented in the DN7 wire format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("expected a UTC timestamp formatted as YYYY-MM-DDTHH:MM:SS.sssZ")]
pub struct InvalidTimestamp;

/// A UTC instant with millisecond precision and a four-digit year.
///
/// The canonical representation is `2027-01-01T12:00:30.000Z`. Use a local
/// monotonic clock to measure elapsed time or enforce a timeout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UtcTimestamp(DateTime<Utc>);

impl UtcTimestamp {
    /// Returns milliseconds since the Unix epoch.
    pub const fn unix_millis(self) -> i64 {
        self.0.timestamp_millis()
    }

    /// Builds a wire timestamp from a Unix clock reading.
    pub fn from_unix_millis(value: i64) -> Result<Self, InvalidTimestamp> {
        let instant = DateTime::from_timestamp_millis(value).ok_or(InvalidTimestamp)?;
        if !(0..=9999).contains(&chrono::Datelike::year(&instant)) {
            return Err(InvalidTimestamp);
        }
        Ok(Self(instant))
    }
}

impl FromStr for UtcTimestamp {
    type Err = InvalidTimestamp;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.len() != 24 || !text.ends_with('Z') {
            return Err(InvalidTimestamp);
        }
        let parsed = DateTime::parse_from_rfc3339(text).map_err(|_| InvalidTimestamp)?;
        // Round-trip through Unix milliseconds to rule out normalization,
        // leap seconds and noncanonical spellings accepted by RFC 3339 parsers.
        let value = Self::from_unix_millis(parsed.timestamp_millis())?;
        if value.to_string() != text {
            return Err(InvalidTimestamp);
        }
        Ok(value)
    }
}

impl fmt::Display for UtcTimestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.to_rfc3339_opts(SecondsFormat::Millis, true))
    }
}

impl Serialize for UtcTimestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for UtcTimestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        crate::text::deserialize(deserializer, "a UTC timestamp with milliseconds")
    }
}
