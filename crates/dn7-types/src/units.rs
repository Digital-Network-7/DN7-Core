use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

/// A counter was out of range or was not a canonical decimal string.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Error)]
#[error("expected a decimal u64 string without signs or leading zeros")]
pub struct InvalidCounter;

fn parse_counter(value: &str) -> Result<u64, InvalidCounter> {
    if value.is_empty()
        || value.len() > 20
        || (value.starts_with('0') && value.len() > 1)
        || !value.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(InvalidCounter);
    }
    value.parse().map_err(|_| InvalidCounter)
}

// Keep units distinct in Rust while encoding the full u64 domain losslessly in JSON.
macro_rules! decimal_unit {
    ($(#[$attr:meta])* $name:ident) => {
        $(#[$attr])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u64);

        impl $name {
            /// Creates a value in this unit.
            pub const fn new(value: u64) -> Self {
                Self(value)
            }

            /// Returns the raw unsigned value.
            pub const fn get(self) -> u64 {
                self.0
            }
        }

        impl FromStr for $name {
            type Err = InvalidCounter;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                parse_counter(value).map(Self)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                crate::text::deserialize(deserializer, "a decimal u64 string")
            }
        }
    };
}

decimal_unit!(
    /// A cumulative byte count, including an acknowledged output position.
    ByteCount
);
decimal_unit!(
    /// A position in a byte stream or file.
    ByteOffset
);
decimal_unit!(
    /// An unsigned message or report sequence number.
    SequenceNumber
);
decimal_unit!(
    /// A bandwidth budget measured in bits per second.
    BitsPerSecond
);

/// A duration in whole milliseconds, serialized as a JSON integer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Milliseconds(u32);

impl Milliseconds {
    /// Creates a duration in milliseconds.
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// Returns the duration in milliseconds.
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// A utilization outside the inclusive range 0–10000.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("basis points must be in 0..=10000")]
pub struct InvalidBasisPoints;

/// A utilization in hundredths of one percent, serialized as a JSON integer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u16")]
pub struct BasisPoints(u16);

impl BasisPoints {
    /// The number of basis points, where 10000 means 100%.
    pub const fn get(self) -> u16 {
        self.0
    }
}

impl TryFrom<u16> for BasisPoints {
    type Error = InvalidBasisPoints;

    fn try_from(value: u16) -> Result<Self, Self::Error> {
        if value > 10_000 {
            return Err(InvalidBasisPoints);
        }
        Ok(Self(value))
    }
}
