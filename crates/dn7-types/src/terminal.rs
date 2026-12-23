use std::fmt;

use serde::de::{Error as _, MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

/// A rejected terminal dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum InvalidTerminalSize {
    /// The column count is outside the supported range.
    #[error("terminal columns must be in 1..={}", TerminalSize::MAX_COLS)]
    Columns,
    /// The row count is outside the supported range.
    #[error("terminal rows must be in 1..={}", TerminalSize::MAX_ROWS)]
    Rows,
}

/// Initial PTY dimensions or a resize request, measured in character cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
pub struct TerminalSize {
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = TerminalSize::MAX_COLS)))]
    cols: u16,
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = TerminalSize::MAX_ROWS)))]
    rows: u16,
}

impl TerminalSize {
    /// Maximum terminal width.
    pub const MAX_COLS: u16 = 1000;
    /// Maximum terminal height.
    pub const MAX_ROWS: u16 = 500;

    /// Checks both dimensions before constructing the value.
    pub fn try_new(cols: u16, rows: u16) -> Result<Self, InvalidTerminalSize> {
        if !(1..=Self::MAX_COLS).contains(&cols) {
            return Err(InvalidTerminalSize::Columns);
        }
        if !(1..=Self::MAX_ROWS).contains(&rows) {
            return Err(InvalidTerminalSize::Rows);
        }
        Ok(Self { cols, rows })
    }

    /// The terminal width in columns.
    pub const fn cols(self) -> u16 {
        self.cols
    }

    /// The terminal height in rows.
    pub const fn rows(self) -> u16 {
        self.rows
    }
}

impl<'de> Deserialize<'de> for TerminalSize {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Deriving Deserialize on a struct alone also accepts positional arrays.
        struct SizeVisitor;
        impl<'de> Visitor<'de> for SizeVisitor {
            type Value = TerminalSize;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a terminal size object with integer cols and rows")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Fields {
                    cols: u16,
                    rows: u16,
                }
                let fields = Fields::deserialize(MapAccessDeserializer::new(map))?;
                TerminalSize::try_new(fields.cols, fields.rows).map_err(A::Error::custom)
            }
        }
        deserializer
            .deserialize_map(SizeVisitor)
            .map_err(|_| D::Error::custom("invalid terminal size"))
    }
}
