//! Independent Agent placement protocol round trips and control link boundaries.

use dn7_protocol::{
    agent::v1 as agent,
    placement::v1::{
        self, Body,
        Direction::{self, AgentDown, AgentUp},
        Message,
    },
    route::v1 as route,
};
use std::{
    env, fs,
    path::{Path, PathBuf},
};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/placement/v1/fixtures")
}

fn channel(name: &str) -> Result<(Direction, Direction)> {
    match name.split('.').next() {
        Some("agent-up") => Ok((AgentUp, AgentDown)),
        Some("agent-down") => Ok((AgentDown, AgentUp)),
        _ => Err("unknown placement direction".into()),
    }
}

fn example(name: &str) -> Result<Message> {
    Ok(v1::decode(
        channel(name)?.0,
        &fs::read(fixtures().join("valid").join(name))?,
    )?)
}

#[test]
fn valid_directions_and_interop() -> Result {
    let out = env::var_os("DN7_PLACEMENT_RUST_OUT").map(PathBuf::from);
    let input = env::var_os("DN7_PLACEMENT_RUST_IN").map(PathBuf::from);
    if let Some(path) = &out {
        fs::create_dir_all(path)?;
    }
    let query = example("agent-up.read.json")?;
    let mut n = 0;
    for entry in fs::read_dir(fixtures().join("valid"))? {
        let name = entry?
            .file_name()
            .into_string()
            .map_err(|_| "fixture name")?;
        let (role, other) = channel(&name)?;
        let message = example(&name)?;
        let bytes = v1::encode(role, &message)?;
        assert_eq!(v1::on_control(role, &bytes)?, Some(message));
        assert_eq!(message.answers(&query), role == AgentDown);
        assert!(v1::decode(other, &bytes).is_err());
        assert!(v1::encode(other, &message).is_err());
        assert!(agent::decode(agent::Direction::ControlReply, &bytes).is_err());
        assert!(route::decode_control(route::Direction::AgentUp, &bytes).is_err());
        assert!(route::decode_control(route::Direction::AgentDown, &bytes).is_err());
        if let Some(path) = &out {
            fs::write(path.join(&name), &bytes)?;
        }
        if let Some(path) = &input {
            assert_eq!(v1::decode(role, &fs::read(path.join(&name))?)?, message);
        }
        n += 1;
    }
    assert_eq!(n, 5);
    Ok(())
}

#[test]
fn rejects_malformed_frames_in_original_bytes() -> Result {
    let mut n = 0;
    for entry in fs::read_dir(fixtures().join("invalid"))? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "fixture name")?;
        let role = channel(&name)?.0;
        let bytes = fs::read(entry.path())?;
        assert!(v1::decode(role, &bytes).is_err(), "{name}");
        assert!(v1::on_control(role, &bytes).is_err(), "{name}");
        n += 1;
    }
    assert_eq!(n, 21);
    Ok(())
}

#[test]
fn budgets_and_legacy_classification() -> Result {
    let mut bytes = v1::encode(AgentUp, &example("agent-up.read.json")?)?;
    bytes.resize(v1::MAX_BYTES, b' ');
    assert!(v1::on_control(AgentUp, &bytes)?.is_some());
    bytes.push(b' ');
    assert!(v1::on_control(AgentUp, &bytes).is_err());
    bytes.pop();
    bytes[2] = 0xff;
    assert!(v1::on_control(AgentUp, &bytes).is_err());
    let legacy =
        fs::read(fixtures().join("../../../route/v1/fixtures/valid/agent-up.allocate.json"))?;
    assert!(v1::on_control(AgentUp, &legacy)?.is_none());
    route::decode_control(route::Direction::AgentUp, &legacy)?;
    assert!(v1::on_control(AgentDown, &vec![b' '; agent::MAX_BYTES + 1]).is_err());
    Ok(())
}

#[test]
fn exact_request_and_live_generation_before_applying_any_plan() -> Result {
    let mut req = example("agent-up.read.json")?;
    let mut reply = example("agent-down.active.json")?;
    assert!(reply.answers(&req));
    let id = req.request_id;
    req.request_id = "7bb9f7c1-6032-4947-9ed7-000000000111".parse()?;
    assert!(!reply.answers(&req));
    req.request_id = id;
    let Body::Read(ref mut control) = req.body else {
        return Err("expected request".into());
    };
    control.control_id = "7bb9f7c1-6032-4947-9ed7-000000000112".parse()?;
    assert!(!reply.answers(&req));
    let Body::State(ref mut state) = reply.body else {
        return Err("expected state".into());
    };
    state.observed_ms = 0;
    assert!(v1::encode(AgentDown, &reply).is_err());
    Ok(())
}
