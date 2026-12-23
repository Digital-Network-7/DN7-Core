//! Portable JSON Schema 2020-12 for the six V1 message directions.
//! Enable the optional schema feature to generate the document.

use dn7_types::{RequestId, TerminalSize};
use schemars::{
    JsonSchema, Schema, SchemaGenerator, generate::SchemaSettings, json_schema,
    transform::RecursiveTransform,
};
use serde_json::{Value, json};

use super::{VERSION, control, http, kind, terminal};
use crate::ErrorPayload;

pub(super) fn progress_state(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "string", "enum": control::Progress::REPORTABLE_STATES})
}

// Limit the shape without doing DNS or trying to parse all IPv6 compression
// rules here. The V1 codecs still parse IP literals and enforce host lengths.
fn dns_or_ipv4() -> String {
    let label = r"[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?";
    let not_number = r"(?!(?:[0-9]+|0[xX][a-fA-F0-9]*)(?:$|[:/]))";
    let octet = r"(?:25[0-5]|2[0-4][0-9]|1[0-9]{2}|[1-9]?[0-9])";
    format!(r"(?:(?:{label}\.)*{not_number}{label}|(?:{octet}\.){{3}}{octet})")
}

const IPV6: &str = r"(?:[0-9a-fA-F]{0,4}:){2}[0-9a-fA-F:.]{0,43}";

pub(super) fn target_host(_: &mut SchemaGenerator) -> Schema {
    let pattern = format!("^(?:{}|{IPV6})$", dns_or_ipv4());
    json_schema!({"type": "string", "maxLength": 253, "pattern": pattern})
}

pub(super) fn relay_url(_: &mut SchemaGenerator) -> Schema {
    // Nonzero ASCII port in the inclusive u16 range. Leading zeroes are legal.
    let port = concat!(
        "0*(?:[1-9][0-9]{0,3}|[1-5][0-9]{4}|6[0-4][0-9]{3}|",
        "65[0-4][0-9]{2}|655[0-2][0-9]|6553[0-5])"
    );
    let pattern = format!(
        r"^wss://(?:{}|\[{IPV6}\])(?::{port})?/ws/v1/terminal$",
        dns_or_ipv4()
    );
    json_schema!({"type": "string", "pattern": pattern})
}

// Ranges and constants already cover these non-standard numeric annotations.
fn portable_numbers(schema: &mut Schema) {
    if matches!(
        schema.get("format").and_then(Value::as_str),
        Some("uint16" | "uint32")
    ) {
        schema.remove("format");
    }
}

#[derive(PartialEq)]
enum Correlation {
    Required,
    Forbidden,
    Optional,
}

// The codecs build the envelope separately from their typed Serde payloads.
// Do the same here so events cannot carry IDs and an absent ID cannot be null.
fn frame<T: JsonSchema>(
    generator: &mut SchemaGenerator,
    kind: &str,
    correlation: Correlation,
) -> Value {
    let mut properties = json!({
        "v": {"const": VERSION},
        "type": {"const": kind},
        "payload": generator.subschema_for::<T>()
    });
    let mut required = vec!["v", "type", "payload"];
    if correlation != Correlation::Forbidden {
        properties["request_id"] = generator.subschema_for::<RequestId>().into();
    }
    if correlation == Correlation::Required {
        required.push("request_id");
    }
    json!({
        "type": "object", "additionalProperties": false,
        "properties": properties, "required": required
    })
}

/// Build a self-contained contract. Select a direction via #/$defs/client,
/// #/$defs/upstream, etc. The root accepts messages from any direction.
pub fn document() -> Value {
    use Correlation::*;
    let mut g = SchemaSettings::draft2020_12()
        .for_serialize()
        .with_transform(RecursiveTransform(portable_numbers))
        .into_generator();
    let request: Value = g.subschema_for::<http::CreateSession>().into();
    let issued: Value = g.subschema_for::<http::Issued>().into();
    let client = [
        frame::<terminal::Attach>(&mut g, kind::SESSION_ATTACH, Required),
        frame::<TerminalSize>(&mut g, kind::TERMINAL_RESIZE, Forbidden),
        frame::<terminal::Ack>(&mut g, kind::TERMINAL_ACK, Forbidden),
        frame::<terminal::Close>(&mut g, kind::SESSION_CLOSE, Forbidden),
    ];
    let error = frame::<ErrorPayload>(&mut g, kind::ERROR, Optional);
    let relay = [
        frame::<terminal::Ready>(&mut g, kind::SESSION_READY, Required),
        frame::<terminal::Closed>(&mut g, kind::SESSION_CLOSED, Forbidden),
        error.clone(),
    ];
    let upstream = [
        frame::<control::Redeem>(&mut g, kind::GRANT_REDEEM, Required),
        frame::<control::Progress>(&mut g, kind::SESSION_PROGRESS, Required),
        frame::<control::Renew>(&mut g, kind::LEASE_RENEW, Required),
    ];
    let downstream = [
        frame::<control::Accepted>(&mut g, kind::GRANT_ACCEPTED, Required),
        frame::<control::Progress>(&mut g, kind::SESSION_PROGRESSED, Required),
        frame::<control::Renewed>(&mut g, kind::LEASE_RENEWED, Required),
        frame::<control::Revoked>(&mut g, kind::LEASE_REVOKED, Forbidden),
        error,
    ];
    let directions = [
        ("request", request),
        ("issued", issued),
        ("client", json!({"oneOf": client})),
        ("relay", json!({"oneOf": relay})),
        ("upstream", json!({"oneOf": upstream})),
        ("downstream", json!({"oneOf": downstream})),
    ];
    let mut defs = g.take_definitions(true);
    let mut refs = Vec::new();
    for (name, definition) in directions {
        defs.insert(name.to_owned(), definition);
        refs.push(json!({"$ref": format!("#/$defs/{name}")}));
    }
    // An error event is legal on two links, so the root uses anyOf.
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "urn:dn7:terminal:v1",
        "title": "DN7 terminal protocol V1",
        "description": "Validate by direction after checking the original UTF-8 JSON tokens. Apply the V1 semantic and session checks separately.",
        "anyOf": refs,
        "$defs": defs
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn checked_in_schema_matches_the_rust_contract() -> Result<(), Box<dyn std::error::Error>> {
        let actual = serde_json::to_string_pretty(&super::document())? + "\n";
        let published = std::fs::read_to_string("../../contracts/v1/schema.json")?;
        assert!(
            actual == published,
            "regenerate contracts/v1/schema.json with export_schema"
        );
        Ok(())
    }
}
