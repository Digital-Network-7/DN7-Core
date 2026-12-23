//! Shared metering examples, rejects and bidirectional Rust/TypeScript round trips.
use dn7_protocol::{
    agent::v1 as agent,
    metering::v1::{self, Body, Direction, Error, Message},
    transfer::v1 as transfer,
};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const CHANNELS: [(Direction, &str); 2] = [(Direction::Up, "up"), (Direction::Down, "down")];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/metering/v1/fixtures")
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
    let out = env::var_os("DN7_METERING_RUST_OUT").map(PathBuf::from);
    let input = env::var_os("DN7_METERING_RUST_IN").map(PathBuf::from);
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
                assert_eq!(v1::decode(other, &bytes), Err(Error::Unexpected), "{name}");
                assert_eq!(
                    v1::encode(other, &original),
                    Err(Error::Unexpected),
                    "{name}"
                );
            }
        }
        for direction in [
            agent::Direction::ControlRequest,
            agent::Direction::ControlReply,
        ] {
            assert!(agent::decode(direction, &bytes).is_err(), "{name}");
        }
        for direction in [transfer::Direction::Up, transfer::Direction::Down] {
            assert!(
                transfer::decode_control(direction, &bytes).is_err(),
                "{name}"
            );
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
    assert_eq!(count, 22);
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
        let role = direction(&name)?;
        let bytes = fs::read(entry.path())?;
        assert!(v1::decode(role, &bytes).is_err(), "{name}");
        count += 1;
    }
    assert_eq!(count, 88);
    Ok(())
}

#[test]
fn rejects_bad_bytes_and_non_metering_operations() -> Result {
    let mut msg = valid("up.acquire.json")?;
    let mut bytes = v1::encode(Direction::Up, &msg)?;
    bytes.resize(v1::MAX_BYTES, b' ');
    assert_eq!(v1::decode(Direction::Up, &bytes)?, msg);
    bytes.push(b' ');
    assert_eq!(v1::decode(Direction::Up, &bytes), Err(Error::Oversize));
    bytes.pop();
    bytes[1] = 0xff;
    assert_eq!(v1::decode(Direction::Up, &bytes), Err(Error::Invalid));
    msg.request_id = None;
    assert_eq!(v1::encode(Direction::Up, &msg), Err(Error::Unexpected));
    let mut stop = valid("down.stop.json")?;
    stop.request_id = valid("up.open.json")?.request_id;
    assert_eq!(v1::encode(Direction::Down, &stop), Err(Error::Unexpected));
    for other in ["agent", "transfer", "route"] {
        let root = fixtures()
            .join("../../../")
            .join(other)
            .join("v1/fixtures/valid");
        let mut n = 0;
        for entry in fs::read_dir(root)? {
            let raw = fs::read(entry?.path())?;
            for (dir, _) in CHANNELS {
                assert!(v1::decode(dir, &raw).is_err());
            }
            n += 1;
        }
        assert!(n > 0)
    }
    Ok(())
}

#[test]
fn match_every_rpc_and_reject_cross_task_answers() -> Result {
    for (q, a) in [
        ("open", "ready"),
        ("acquire", "granted"),
        ("acquire", "denied-conflict"),
        ("renew", "renewed"),
        ("report", "recorded"),
        ("return", "returned"),
    ] {
        let request = valid(&format!("up.{q}.json"))?;
        let mut reply = valid(&format!("down.{a}.json"))?;
        assert!(reply.is_reply_to(&request));
        assert!(!request.is_reply_to(&reply));
        assert!(!valid("down.stop.json")?.is_reply_to(&request));
        reply.request_id = None;
        assert!(!reply.is_reply_to(&request));
        reply.request_id = request.request_id;
        let different = "c0a1cafe-0707-4707-8707-000000000099";
        match &mut reply.body {
            Body::Ready(v) => v.instance_id = different.parse()?,
            Body::Granted(v) => v.task_id = different.parse()?,
            Body::Denied(v) => v.control.control_id = different.parse()?,
            Body::Renewed(v) => v.scope.allocation_id = different.parse()?,
            Body::Recorded(v) => v.down = dn7_types::ByteCount::new(12),
            Body::Returned(v) => v.task_count += 1,
            _ => return Err("unexpected reply".into()),
        }
        assert!(!reply.is_reply_to(&request));
    }
    Ok(())
}
