//! Check raw shared fixtures. Optional directories drive a second implementation
//! without requiring Node or a network connection for ordinary Rust tests.

use dn7_protocol::{
    ErrorCode,
    v1::{CodecError, MAX_BINARY_BYTES, control, http, terminal},
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    env, fs,
    path::{Path, PathBuf},
};

fn exchange_paths(kind: &str) -> (Option<PathBuf>, Option<PathBuf>) {
    let dir = |var| env::var_os(var).map(|path| PathBuf::from(path).join(kind));
    (dir("DN7_RUST_OUT"), dir("DN7_RUST_IN"))
}

fn round_trip(direction: &str, raw: &[u8]) -> Result<Vec<u8>, CodecError> {
    match direction {
        "request" => http::encode_request(&http::decode_request(raw)?),
        "issued" => http::encode_issued(&http::decode_issued(raw)?),
        "client" => terminal::encode_client(&terminal::decode_client(raw)?),
        "relay" => terminal::encode_relay(&terminal::decode_relay(raw)?),
        "upstream" => control::encode_relay(&control::decode_relay(raw)?),
        "downstream" => control::encode_server(&control::decode_server(raw)?),
        _ => panic!("unknown fixture category {direction}"),
    }
}

// An encoder failure alone is not evidence that a malformed input was rejected.
fn decode_only(direction: &str, raw: &[u8]) -> Result<(), CodecError> {
    match direction {
        "request" => http::decode_request(raw).map(drop),
        "issued" => http::decode_issued(raw).map(drop),
        "client" => terminal::decode_client(raw).map(drop),
        "relay" => terminal::decode_relay(raw).map(drop),
        "upstream" => control::decode_relay(raw).map(drop),
        "downstream" => control::decode_server(raw).map(drop),
        _ => panic!("unknown fixture category {direction}"),
    }
}

#[test]
fn reject_invalid_utf8_inside_a_ticket() -> Result<(), Box<dyn std::error::Error>> {
    let mut raw =
        include_bytes!("../../../contracts/v1/fixtures/valid/client/attach.json").to_vec();
    let ticket = b"EXAMPLE_ONLY";
    let start = raw
        .windows(ticket.len())
        .position(|s| s == ticket)
        .ok_or("missing test ticket")?;
    raw[start] = 0xff;
    assert_eq!(decode_only("client", &raw), Err(CodecError::InvalidMessage));
    Ok(())
}

#[test]
fn shared_pty_chunks_round_trip_byte_for_byte() -> Result<(), Box<dyn std::error::Error>> {
    let vectors: BTreeMap<String, Vec<String>> = serde_json::from_str(include_str!(
        "../../../contracts/v1/vectors/pty-chunks.json"
    ))?;
    let (out, back) = exchange_paths("pty");
    assert_eq!(MAX_BINARY_BYTES, 32 * 1024);
    for direction in ["client", "relay"] {
        let mut chunks = Vec::new();
        for hex in &vectors[direction] {
            assert!(hex.len().is_multiple_of(2) && hex.bytes().all(|b| b.is_ascii_hexdigit()));
            let bytes = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
                .collect::<Result<Vec<_>, _>>()?;
            chunks.push(bytes);
        }
        // The first pair splits U+4E2D. The final vector is arbitrary binary.
        assert_eq!(chunks.len(), 3);
        assert!(std::str::from_utf8(&chunks[0]).is_err());
        assert!(std::str::from_utf8(&chunks[1]).is_err());
        assert!(std::str::from_utf8(&chunks[..2].concat())?.contains('\u{4e2d}'));
        assert!(std::str::from_utf8(&chunks[2]).is_err());

        let mut boundary: Vec<_> = (0..=u8::MAX).cycle().take(MAX_BINARY_BYTES + 1).collect();
        assert_eq!(
            terminal::validate_chunk(&boundary),
            Err(CodecError::TooLarge)
        );
        boundary.pop();
        chunks.push(boundary);
        if let Some(out) = &out {
            fs::create_dir_all(out.join(direction))?;
        }
        for (index, expected) in chunks.iter().enumerate() {
            let name = Path::new(direction).join(format!("{index}.bin"));
            let checked = terminal::validate_chunk(expected)?;
            assert_eq!(checked, expected, "{name:?}");
            if let Some(out) = &out {
                fs::write(out.join(&name), checked)?;
            }
            if let Some(back) = &back {
                let returned = fs::read(back.join(&name))?;
                assert_eq!(terminal::validate_chunk(&returned)?, expected, "{name:?}");
            }
        }
    }
    Ok(())
}

#[test]
fn unknown_errors_are_receive_only() -> Result<(), CodecError> {
    let relay = terminal::decode_relay(include_bytes!(
        "../../../contracts/v1/fixtures/receive-only/relay/unknown-error.json"
    ))?;
    let server = control::decode_server(include_bytes!(
        "../../../contracts/v1/fixtures/receive-only/downstream/unknown-error.json"
    ))?;
    let terminal::RelayMessage::Error(event) = &relay else {
        panic!("expected a terminal error");
    };
    let control::ServerMessage::Error(reply) = &server else {
        panic!("expected a control error");
    };
    for (failure, fatal) in [(event, true), (reply, false)] {
        assert_eq!(failure.payload.code(), ErrorCode::Unknown);
        assert_eq!(failure.payload.fatal(), fatal);
        assert!(!failure.payload.retryable());
    }
    assert_eq!(terminal::encode_relay(&relay), Err(CodecError::Encode));
    assert_eq!(control::encode_server(&server), Err(CodecError::Encode));
    Ok(())
}

#[test]
fn shared_wire_examples() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new("../../contracts/v1/fixtures");
    let (out, back) = exchange_paths("json");
    let mut totals = [0; 2];
    for (index, category) in ["valid", "invalid"].into_iter().enumerate() {
        for dir in fs::read_dir(root.join(category))? {
            let dir = dir?;
            let name = dir.file_name();
            let direction = name.to_str().ok_or("non-UTF8 direction")?;
            if direction.starts_with('.') {
                continue;
            }
            for file in fs::read_dir(dir.path())? {
                let path = file?.path();
                if path
                    .file_name()
                    .is_some_and(|s| s.to_string_lossy().starts_with('.'))
                {
                    continue;
                }
                let file_name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .ok_or("missing UTF-8 name")?;
                let name = Path::new(direction).join(file_name);
                let raw = fs::read(&path)?;
                totals[index] += 1;
                if category == "invalid" {
                    let expected = match file_name {
                        "wrong-direction.json" | "unknown-type.json" => CodecError::UnexpectedType,
                        "unsupported-version.json" => CodecError::UnsupportedVersion,
                        "missing-request-id.json" | "unexpected-request-id.json" => {
                            CodecError::InvalidCorrelation
                        }
                        _ => CodecError::InvalidMessage,
                    };
                    assert_eq!(decode_only(direction, &raw), Err(expected), "{name:?}");
                    continue;
                }
                let encoded = round_trip(direction, &raw).map_err(|e| format!("{name:?}: {e}"))?;
                // Only compare materialized objects after the raw input has passed.
                let expected: Value = serde_json::from_slice(&raw)?;
                assert_eq!(
                    serde_json::from_slice::<Value>(&encoded)?,
                    expected,
                    "{name:?}"
                );
                if let Some(out) = &out {
                    fs::create_dir_all(out.join(direction))?;
                    fs::write(out.join(&name), &encoded)?;
                }
                if let Some(back) = &back {
                    let returned = round_trip(direction, &fs::read(back.join(&name))?)?;
                    assert_eq!(
                        serde_json::from_slice::<Value>(&returned)?,
                        expected,
                        "{name:?}"
                    );
                }
            }
        }
    }
    assert!(totals[0] >= 33 && totals[1] >= 63);
    Ok(())
}
