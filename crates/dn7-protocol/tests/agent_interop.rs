//! Shared Agent examples, rejects and bidirectional Rust/TypeScript round trips.
use dn7_protocol::agent::v1::{self, Body, CodecError, Direction, Message};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const CHANNELS: [(Direction, &str); 6] = [
    (Direction::EnrollmentRequest, "enrollment-request"),
    (Direction::EnrollmentReply, "enrollment-reply"),
    (Direction::OwnerRequest, "owner-request"),
    (Direction::OwnerReply, "owner-reply"),
    (Direction::ControlRequest, "control-request"),
    (Direction::ControlReply, "control-reply"),
];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/agent/v1/fixtures")
}
fn direction(name: &str) -> Result<Direction> {
    let prefix = name.split('.').next().ok_or("expected direction")?;
    CHANNELS
        .iter()
        .find(|(_, role)| *role == prefix)
        .map(|(d, _)| *d)
        .ok_or_else(|| "invalid fixture direction".into())
}

fn valid(name: &str) -> Result<Message> {
    Ok(v1::decode(
        direction(name)?,
        &fs::read(fixtures().join("valid").join(name))?,
    )?)
}

#[test]
fn valid_round_trip_and_role_isolation() -> Result {
    let out = env::var_os("DN7_AGENT_RUST_OUT").map(PathBuf::from);
    let input = env::var_os("DN7_AGENT_RUST_IN").map(PathBuf::from);
    if let Some(dir) = &out {
        fs::create_dir_all(dir)?;
    }
    let mut count = 0;
    for entry in fs::read_dir(fixtures().join("valid"))? {
        let name = entry?
            .file_name()
            .into_string()
            .map_err(|_| "expected fixture name")?;
        let role = direction(&name)?;
        let original = valid(&name)?;
        let bytes = v1::encode(role, &original)?;
        assert_eq!(v1::decode(role, &bytes)?, original, "{name}");
        for (other, _) in CHANNELS {
            if other != role {
                assert_eq!(
                    v1::decode(other, &bytes),
                    Err(CodecError::Direction),
                    "{name}"
                );
                assert_eq!(
                    v1::encode(other, &original),
                    Err(CodecError::Direction),
                    "{name}"
                );
            }
        }
        if let Some(root) = &out {
            fs::write(root.join(&name), &bytes)?
        }
        if let Some(root) = &input {
            let received = v1::decode(role, &fs::read(root.join(&name))?)?;
            assert_eq!(received, original, "{name}");
        }
        count += 1;
    }
    assert_eq!(count, 21);
    Ok(())
}

#[test]
fn rejects_every_invalid_fixture_before_reserialization() -> Result {
    let mut count = 0;
    for entry in fs::read_dir(fixtures().join("invalid"))? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "expected fixture name")?;
        assert!(
            v1::decode(direction(&name)?, &fs::read(entry.path())?).is_err(),
            "{name}"
        );
        count += 1;
    }
    assert_eq!(count, 66);
    Ok(())
}

#[test]
fn size_utf8_correlation_and_offline_redaction() -> Result {
    let role = Direction::EnrollmentReply;
    let msg = valid("enrollment-reply.pending.json")?;
    let Body::PairingPending(pending) = &msg.body else {
        return Err("expected pending".into());
    };
    assert!(!format!("{msg:?}").contains(pending.code.expose()));
    let mut raw = v1::encode(role, &msg)?;
    let mut malformed = raw.clone();
    let digit = malformed
        .windows(8)
        .position(|s| s == pending.code.expose().as_bytes())
        .ok_or("code bytes")?;
    malformed[digit] = 0xff;
    let err = v1::decode(role, &malformed)
        .err()
        .ok_or("invalid UTF-8 accepted")?;
    assert!(!err.to_string().contains(pending.code.expose()));
    raw.resize(v1::MAX_BYTES, b' ');
    assert_eq!(v1::decode(role, &raw)?, msg);
    raw.push(b' ');
    assert_eq!(v1::decode(role, &raw), Err(CodecError::Oversize));
    assert_eq!(
        v1::encode(
            role,
            &Message {
                request_id: None,
                ..msg
            }
        ),
        Err(CodecError::Correlation)
    );
    Ok(())
}

#[test]
fn validate_programmatic_payloads_before_encoding() -> Result {
    let mut confirm = valid("owner-request.confirm.json")?;
    let Body::PairingConfirm(c) = &mut confirm.body else {
        return Err("expected confirmation".into());
    };
    c.confirm = false;
    assert_eq!(
        v1::encode(Direction::OwnerRequest, &confirm),
        Err(CodecError::Invalid)
    );
    let mut heartbeat = valid("control-request.metrics.json")?;
    let Body::Heartbeat(p) = &mut heartbeat.body else {
        return Err("expected heartbeat".into());
    };
    p.metrics.as_mut().ok_or("metrics")?.memory.total_bytes =
        dn7_protocol::types::ByteCount::new(0);
    assert_eq!(
        v1::encode(Direction::ControlRequest, &heartbeat),
        Err(CodecError::Invalid)
    );
    Ok(())
}

#[test]
fn request_ids_do_not_override_role_or_payload_correlation() -> Result {
    for (request, reply) in [
        ("enrollment-request.start", "enrollment-reply.pending"),
        ("enrollment-request.start", "enrollment-reply.error"),
        ("owner-request.preview", "owner-reply.previewed"),
        ("owner-request.replace", "owner-reply.replacement"),
        ("owner-request.confirm", "owner-reply.confirmed"),
        ("owner-request.confirm", "owner-reply.error"),
        ("owner-request.revoke", "owner-reply.revoked"),
        ("control-request.register", "control-reply.registered"),
        ("control-request.metrics", "control-reply.received"),
        ("control-request.ping", "control-reply.error"),
    ] {
        let request = valid(&format!("{request}.json"))?;
        let mut reply = valid(&format!("{reply}.json"))?;
        assert!(reply.is_reply_to(&request));
        assert!(!request.is_reply_to(&reply));
        reply.request_id = None;
        assert!(!reply.is_reply_to(&request));
    }
    for (request, reply) in [
        ("enrollment-request.start", "enrollment-reply.bound"),
        ("owner-request.replace", "owner-reply.previewed"),
        ("owner-request.revoke", "owner-reply.confirmed"),
        ("control-request.register", "owner-reply.error"),
        ("control-request.ping", "control-reply.received"),
        ("control-request.metrics", "control-reply.revoked"),
    ] {
        let request = valid(&format!("{request}.json"))?;
        let mut reply = valid(&format!("{reply}.json"))?;
        reply.request_id = request.request_id;
        assert!(!reply.is_reply_to(&request));
    }
    let register = valid("control-request.register.json")?;
    let mut registered = valid("control-reply.registered.json")?;
    let Body::Registered(reply) = &mut registered.body else {
        return Err("expected registration".into());
    };
    reply.control.boot_id = "5327bf77-6b1b-4882-bf78-9242bb364441".parse()?;
    assert!(!registered.is_reply_to(&register));
    Ok(())
}
