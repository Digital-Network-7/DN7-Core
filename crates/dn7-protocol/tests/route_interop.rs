//! Shared route examples, rejects and bidirectional Rust/TypeScript round trips.
use dn7_protocol::{
    agent::v1 as agent,
    route::v1::{self, Body, ControlFrame, Direction, Error, Message},
};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const CHANNELS: [(Direction, &str); 6] = [
    (Direction::AgentUp, "agent-up"),
    (Direction::AgentDown, "agent-down"),
    (Direction::RelayUp, "relay-up"),
    (Direction::RelayDown, "relay-down"),
    (Direction::StandbyUp, "standby-up"),
    (Direction::StandbyDown, "standby-down"),
];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/route/v1/fixtures")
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
    let out = env::var_os("DN7_ROUTE_RUST_OUT").map(PathBuf::from);
    let input = env::var_os("DN7_ROUTE_RUST_IN").map(PathBuf::from);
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
        if matches!(role, Direction::AgentUp | Direction::AgentDown) {
            assert!(
                matches!(v1::decode_control(role, &bytes)?, ControlFrame::Route(ref r) if *r == original)
            );
        } else {
            assert!(v1::decode_control(role, &bytes).is_err());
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
    assert_eq!(count, 20);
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
        assert!(v1::decode_control(role, &bytes).is_err(), "{name}");
        count += 1;
    }
    assert_eq!(count, 70);
    Ok(())
}

#[test]
fn opt_in_dispatch_preserves_each_original_agent_frame() -> Result {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/agent/v1/fixtures/valid");
    let mut count = 0;
    for entry in fs::read_dir(root)? {
        let item = entry?;
        let name = item.file_name();
        let (agent_role, role) = match name.to_str().and_then(|s| s.split('.').next()) {
            Some("control-request") => (agent::Direction::ControlRequest, Direction::AgentUp),
            Some("control-reply") => (agent::Direction::ControlReply, Direction::AgentDown),
            _ => continue,
        };
        let bytes = fs::read(item.path())?;
        let original = agent::decode(agent_role, &bytes)?;
        assert_eq!(
            v1::decode_control(role, &bytes)?,
            ControlFrame::Agent(original)
        );
        assert!(v1::decode(role, &bytes).is_err());
        count += 1;
    }
    assert_eq!(count, 8);
    Ok(())
}

#[test]
fn credentials_and_invalid_bytes_do_not_enter_diagnostics() -> Result {
    let mut msg = valid("agent-down.assigned.json")?;
    let Body::Assigned(ref a) = msg.body else {
        return Err("assignment".into());
    };
    let debug = format!("{msg:?}");
    assert!(debug.contains("[REDACTED]") && !debug.contains(a.ticket.expose()));
    let proof = valid("standby-down.accepted.json")?;
    let Body::Accepted(ref p) = proof.body else {
        return Err("proof".into());
    };
    assert!(!format!("{proof:?}").contains(p.challenge.expose()));
    let role = Direction::AgentDown;
    let mut raw = v1::encode(role, &msg)?;
    raw.resize(v1::MAX_BYTES, b' ');
    assert_eq!(v1::decode(role, &raw)?, msg);
    raw.push(b' ');
    assert_eq!(v1::decode_control(role, &raw), Err(Error::Oversize));
    raw.pop();
    raw[2] = 0xff;
    assert_eq!(v1::decode(role, &raw), Err(Error::Invalid));
    msg.request_id = None;
    assert_eq!(v1::encode(role, &msg), Err(Error::Unexpected));
    Ok(())
}

#[test]
fn replies_match_id_role_generation_and_sequence() -> Result {
    for (req, reply) in [
        ("agent-up.allocate", "agent-down.assigned"),
        ("agent-up.allocate", "agent-down.unavailable"),
        ("standby-up.open", "standby-down.accepted"),
        ("relay-up.redeem", "relay-down.granted"),
        ("relay-up.redeem", "relay-down.denied"),
        ("agent-up.confirm", "agent-down.ready"),
        ("agent-up.refresh", "agent-down.refreshed"),
        ("relay-up.renew", "relay-down.renewed"),
    ] {
        let req = valid(&format!("{req}.json"))?;
        let mut reply = valid(&format!("{reply}.json"))?;
        assert!(reply.is_reply_to(&req));
        assert!(!req.is_reply_to(&reply));
        reply.request_id = None;
        assert!(!reply.is_reply_to(&req));
    }
    let req = valid("agent-up.refresh.json")?;
    let mut reply = valid("agent-down.refreshed.json")?;
    let Body::Refreshed(ref mut body) = reply.body else {
        return Err("renewal".into());
    };
    body.sequence = dn7_types::SequenceNumber::new(2);
    assert!(!reply.is_reply_to(&req));
    let mut req = valid("agent-up.confirm.json")?;
    let Body::Confirm(ref mut proof) = req.body else {
        return Err("confirm".into());
    };
    proof.route.control.control_id = "7bb9f7c1-6032-4947-9ed7-000000000121".parse()?;
    assert!(!valid("agent-down.ready.json")?.is_reply_to(&req));
    Ok(())
}
