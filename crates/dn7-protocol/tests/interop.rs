//! Check raw shared fixtures. Optional directories drive a second implementation
//! without requiring Node or a network connection for ordinary Rust tests.

use dn7_protocol::{
    ErrorCode,
    v1::{CodecError, control, http, terminal},
};
use serde_json::Value;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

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
fn rejected_on_decode(direction: &str, raw: &[u8]) -> bool {
    match direction {
        "request" => http::decode_request(raw).is_err(),
        "issued" => http::decode_issued(raw).is_err(),
        "client" => terminal::decode_client(raw).is_err(),
        "relay" => terminal::decode_relay(raw).is_err(),
        "upstream" => control::decode_relay(raw).is_err(),
        "downstream" => control::decode_server(raw).is_err(),
        _ => panic!("unknown fixture category {direction}"),
    }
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
    let out = env::var_os("DN7_RUST_OUT").map(PathBuf::from);
    let back = env::var_os("DN7_RUST_IN").map(PathBuf::from);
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
                let name = Path::new(direction).join(path.file_name().ok_or("missing name")?);
                let raw = fs::read(&path)?;
                totals[index] += 1;
                if category == "invalid" {
                    assert!(
                        rejected_on_decode(direction, &raw),
                        "unexpected acceptance of {name:?}"
                    );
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
    assert!(totals[0] >= 29 && totals[1] >= 53);
    Ok(())
}
