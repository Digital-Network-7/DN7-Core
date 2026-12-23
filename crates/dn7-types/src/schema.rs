//! Schemas for values whose JSON spelling differs from their Rust storage.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};

use crate::{
    AccountId, BitsPerSecond, ByteCount, ByteOffset, DeviceId, IdentityId, RelayId, RequestId,
    SequenceNumber, SessionId, SessionLeaseId, SessionTicket, UtcTimestamp,
};

macro_rules! wire_strings {
    ($definition:literal, $schema:expr, $($ty:ty),+ $(,)?) => {
        $(
            impl JsonSchema for $ty {
                fn schema_name() -> Cow<'static, str> {
                    Cow::Borrowed($definition)
                }

                fn json_schema(_: &mut SchemaGenerator) -> Schema {
                    $schema
                }
            }
        )+
    };
}

wire_strings!(
    "UuidV4",
    json_schema!({
        "type": "string",
        "pattern": "^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$"
    }),
    AccountId,
    DeviceId,
    IdentityId,
    RelayId,
    RequestId,
    SessionId,
    SessionLeaseId,
);

// JSON Schema numeric bounds do not apply to decimal strings. For a 20-digit
// value, enumerate the position of the first digit below the u64 limit.
fn counter_pattern() -> String {
    let limit = u64::MAX.to_string();
    let mut alternatives = vec!["0".to_owned(), "[1-9][0-9]{0,18}".to_owned()];
    for (i, digit) in limit.bytes().enumerate().skip(1) {
        if digit != b'0' {
            alternatives.push(format!(
                "{}[0-{}][0-9]{{{}}}",
                &limit[..i],
                digit - b'1',
                limit.len() - i - 1
            ));
        }
    }
    alternatives.push(limit);
    format!("^({})$", alternatives.join("|"))
}

wire_strings!(
    "DecimalU64",
    json_schema!({"type": "string", "pattern": counter_pattern()}),
    ByteCount,
    ByteOffset,
    SequenceNumber,
    BitsPerSecond,
);

wire_strings!(
    "UtcTimestamp",
    json_schema!({
        "type": "string",
        "pattern": r"^[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]\.[0-9]{3}Z$",
        "description": "Canonical UTC milliseconds. Also check calendar validity."
    }),
    UtcTimestamp,
);

wire_strings!(
    "SessionTicket",
    json_schema!({
        "type": "string", "minLength": 1, "maxLength": SessionTicket::MAX_JSON_BYTES - 2,
        "description": "Also bound the compact UTF-8 JSON encoding including quotes and escapes."
    }),
    SessionTicket,
);
