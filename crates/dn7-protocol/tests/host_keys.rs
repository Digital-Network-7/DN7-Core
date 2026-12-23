//! Shared owner review fixtures and binding transitions.
use dn7_protocol::host_keys::v1::*;
use std::{
    env, fs,
    path::{Path, PathBuf},
};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/host-keys/v1/fixtures")
}
fn load() -> Result<Review> {
    Ok(decode_review(&fs::read(
        fixtures().join("valid/review.pending.json"),
    )?)?)
}
fn act(review: &Review, action: Action) -> Decision {
    Decision {
        action,
        target: review.target.clone(),
    }
}

#[test]
fn original_wire_and_reencoded_bytes_agree_in_both_directions() -> Result {
    let out = env::var_os("DN7_KEYS_RUST_OUT").map(PathBuf::from);
    let shared = env::var_os("DN7_KEYS_RUST_IN").map(PathBuf::from);
    if let Some(path) = &out {
        fs::create_dir_all(path)?;
    }
    let mut valid = 0;
    for path in fs::read_dir(fixtures().join("valid"))? {
        let path = path?;
        let name = path.file_name();
        let input = fs::read(path.path())?;
        let encoded = if name.to_string_lossy().starts_with("review.") {
            let record = decode_review(&input)?;
            assert!(decode_decision(&input).is_err());
            let encoded = encode_review(&record)?;
            assert_eq!(decode_review(&encoded)?, record);
            if let Some(dir) = &shared {
                assert_eq!(decode_review(&fs::read(dir.join(&name))?)?, record);
            }
            encoded
        } else {
            let record = decode_decision(&input)?;
            assert!(decode_review(&input).is_err());
            let encoded = encode_decision(&record)?;
            assert_eq!(decode_decision(&encoded)?, record);
            if let Some(dir) = &shared {
                assert_eq!(decode_decision(&fs::read(dir.join(&name))?)?, record);
            }
            encoded
        };
        if let Some(dir) = &out {
            fs::write(dir.join(name), encoded)?;
        }
        valid += 1;
    }
    assert_eq!(valid, 11);
    let mut invalid = 0;
    for path in fs::read_dir(fixtures().join("invalid"))? {
        let path = path?;
        let raw = fs::read(path.path())?;
        assert!(decode_review(&raw).is_err(), "{:?}", path.file_name());
        assert!(decode_decision(&raw).is_err(), "{:?}", path.file_name());
        invalid += 1;
    }
    assert_eq!(invalid, 83);
    Ok(())
}

#[test]
fn check_size_utf8_and_construction_before_encoding() -> Result {
    let mut record = load()?;
    let mut raw = encode_review(&record)?;
    raw.resize(MAX_BYTES, b' ');
    assert_eq!(decode_review(&raw)?, record);
    raw.push(b' ');
    assert_eq!(decode_review(&raw), Err(Error::Oversize));
    raw.pop();
    raw[1] = 0xff;
    assert_eq!(decode_review(&raw), Err(Error::Invalid));
    record.target.fingerprint.push('=');
    assert_eq!(encode_review(&record), Err(Error::Invalid));
    assert_eq!(
        encode_decision(&act(&record, Action::Confirm)),
        Err(Error::Invalid)
    );
    Ok(())
}

#[test]
fn old_approvals_never_reappear_after_rotation_or_revocation() -> Result {
    let initial = load()?;
    assert_eq!(initial, Review::pending(initial.target.clone())?);
    assert_eq!(
        initial.decide(1, &act(&initial, Action::Revoke)),
        Err(Error::Conflict)
    );
    let confirm = act(&initial, Action::Confirm);
    let first = initial.decide(1, &confirm)?;
    assert_eq!(first.state, State::Trusted);
    assert_eq!(first.decide(1, &confirm), Err(Error::Stale));
    assert_eq!(first.decide(2, &confirm), Err(Error::Conflict));
    assert_eq!(first.reconcile(first.target.clone())?, first);
    let revoked = first.decide(2, &act(&first, Action::Revoke))?;
    assert_eq!(revoked.state, State::Revoked);
    assert_eq!(revoked.reconcile(revoked.target.clone())?, revoked);
    assert_eq!(revoked.decide(1, &confirm), Err(Error::Stale));
    let again = revoked.decide(3, &confirm)?;
    assert_eq!(again.state, State::Trusted);
    let mut other = first.target.clone();
    other.port += 1;
    let changed = again.reconcile(other.clone())?;
    assert_eq!(changed.state, State::Changed);
    assert_eq!(changed.previous, Some(first.target.clone()));
    other.identity_version += 1;
    let later = changed.reconcile(other)?;
    assert_eq!(later.previous, changed.previous);
    assert_eq!(later.decide(later.version, &confirm), Err(Error::Stale));
    let returned = later.reconcile(first.target.clone())?;
    assert_eq!(returned.version, 7);
    assert_eq!(returned.state, State::Pending);
    assert!(returned.previous.is_none());
    assert_eq!(returned.decide(1, &confirm), Err(Error::Stale));
    let approved = later.decide(later.version, &act(&later, Action::Confirm))?;
    assert_eq!(approved.state, State::Trusted);
    assert!(approved.previous.is_none());
    Ok(())
}

#[test]
fn bind_every_target_field_and_never_wrap_a_revision() -> Result {
    let record = load()?;
    let trusted = record.decide(1, &act(&record, Action::Confirm))?;
    let target = &record.target;
    let mut another = target.clone();
    another.device_id = target.identity_id.to_string().parse()?;
    assert_eq!(trusted.reconcile(another), Err(Error::Invalid));
    for t in [
        Target {
            device_version: target.device_version + 1,
            ..target.clone()
        },
        Target {
            identity_version: target.identity_version + 1,
            ..target.clone()
        },
        Target {
            identity_id: target.device_id.to_string().parse()?,
            ..target.clone()
        },
        Target {
            host: "different.example.invalid".to_owned(),
            ..target.clone()
        },
        Target {
            port: 65535,
            ..target.clone()
        },
        Target {
            fingerprint: target.fingerprint.replacen(":A", ":B", 1),
            ..target.clone()
        },
    ] {
        assert_ne!(&t, target);
        let decision = Decision {
            action: Action::Confirm,
            target: t.clone(),
        };
        assert_eq!(record.decide(1, &decision), Err(Error::Stale));
        let next = trusted.reconcile(t)?;
        assert_eq!(next.state, State::Changed);
        assert_eq!(next.previous.as_ref(), Some(target));
        assert_eq!(decode_review(&encode_review(&next)?)?, next);
    }
    let mut last = record;
    last.version = MAX_VERSION;
    assert_eq!(
        last.decide(MAX_VERSION, &act(&last, Action::Confirm)),
        Err(Error::Exhausted)
    );
    assert_eq!(
        last.reconcile(Target {
            port: 23,
            ..last.target.clone()
        }),
        Err(Error::Exhausted)
    );
    Ok(())
}
