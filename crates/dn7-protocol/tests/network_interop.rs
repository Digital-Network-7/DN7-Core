//! Byte-exact direction, object and revision checks for network invalidations.
use dn7_protocol::{
    network::v1::{self, Direction::*, MAX_BYTES, MAX_REVISION},
    route::v1 as route,
};
use std::{env, fs, path::PathBuf};
type Result = std::result::Result<(), Box<dyn std::error::Error>>;
const VALID: &str = include_str!("../../../contracts/network/v1/valid.jsonl");
const INVALID: &str = include_str!("../../../contracts/network/v1/invalid.jsonl");

#[test]
fn directions_and_carrier_receipts() -> Result {
    let dst = env::var_os("DN7_NETWORK_RUST_OUT").map(PathBuf::from);
    let src = env::var_os("DN7_NETWORK_RUST_IN").map(PathBuf::from);
    if let Some(dir) = &dst {
        fs::create_dir_all(dir)?;
    }
    assert_eq!(VALID.lines().count(), 4);
    for (index, line) in VALID.lines().enumerate() {
        let msg = v1::decode(Down, line.as_bytes())?;
        let mut bound = line.as_bytes().to_vec();
        bound.resize(MAX_BYTES, b' ');
        assert_eq!(v1::decode(Down, &bound)?, msg);
        bound.push(b' ');
        assert!(v1::decode(Down, &bound).is_err());
        for (direction, wrong, label) in [(Down, Up, "down"), (Up, Down, "up")] {
            let raw = v1::encode(direction, &msg)?;
            assert_eq!(v1::decode(direction, &raw)?, msg);
            assert!(v1::decode(wrong, &raw).is_err());
            assert!(route::decode(route::Direction::RelayUp, &raw).is_err());
            assert!(route::decode(route::Direction::RelayDown, &raw).is_err());
            let name = format!("{index}.{label}.json");
            if let Some(dir) = &dst {
                fs::write(dir.join(&name), &raw)?;
            }
            if let Some(dir) = &src {
                assert_eq!(v1::decode(direction, &fs::read(dir.join(&name))?)?, msg);
            }
        }
    }
    Ok(())
}

#[test]
fn ambiguous_payloads_and_overflows() -> Result {
    let mut n = 0;
    for raw in INVALID.lines() {
        for dir in [Up, Down] {
            assert!(v1::decode(dir, raw.as_bytes()).is_err(), "case {n}");
        }
        n += 1;
    }
    assert!(n >= 27);
    for raw in [b"\xff".as_slice(), b"", b"\xef\xbb\xbf{}"] {
        assert!(v1::decode(Down, raw).is_err());
    }
    let mut msg = v1::decode(Down, VALID.lines().nth(1).ok_or("missing test")?.as_bytes())?;
    for revision in [0, MAX_REVISION + 1, u64::MAX] {
        msg.change.as_mut().ok_or("missing change")?.revision = revision;
        assert!(v1::encode(Down, &msg).is_err());
        assert!(v1::encode(Up, &msg).is_err());
    }
    Ok(())
}
