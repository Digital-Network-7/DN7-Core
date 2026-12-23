//! Enrollment and heartbeat decisions do not require sockets or wall-clock sleeps.
use dn7_protocol::agent::v1::*;
use dn7_protocol::types::{SequenceNumber, UtcTimestamp};
use std::time::Duration;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

macro_rules! load {
    ($direction:ident, $file:literal, $kind:ident) => {{
        let raw = include_bytes!(concat!(
            "../../../contracts/agent/v1/fixtures/valid/",
            $file,
            ".json"
        ));
        let Body::$kind(payload) = decode(Direction::$direction, raw)?.body else {
            return Err("wrong fixture type".into());
        };
        payload
    }};
}
fn context() -> Result<BrowserContext> {
    Ok(BrowserContext {
        account: "312e7c25-8202-4806-8cf2-a8f9d37456ac".parse()?,
        login: "e216132b-19b9-4813-a1fb-7f4fe9c3d31a".parse()?,
    })
}

#[test]
fn explicit_review_is_bound_to_its_session_and_consumable_once() -> Result {
    let owner = context()?;
    let start = load!(EnrollmentRequest, "enrollment-request.start", PairingStart);
    let pending = load!(EnrollmentReply, "enrollment-reply.pending", PairingPending);
    let lookup = load!(OwnerRequest, "owner-request.preview", PairingPreview);
    let preview = load!(OwnerReply, "owner-reply.previewed", PairingPreviewed);
    let cmd = load!(OwnerRequest, "owner-request.confirm", PairingConfirm);
    let now: UtcTimestamp = "2027-04-12T12:20:00.000Z".parse()?;
    let issue = || Approval::issue(owner, &start, &pending, &lookup, preview.clone(), now);
    let mut approval = issue()?;
    let wrong_login = BrowserContext {
        login: "e216132b-19b9-4813-a1fb-7f4fe9c3d31b".parse()?,
        ..owner
    };
    let wrong_owner = BrowserContext {
        account: "312e7c25-8202-4806-8cf2-a8f9d37456ab".parse()?,
        ..owner
    };
    for login in [wrong_login, wrong_owner] {
        assert_eq!(
            approval.consume(login, &cmd, None, now),
            Err(TransitionError::Mismatch)
        );
    }
    let other = "e216132b-19b9-4813-a1fb-7f4fe9c3d31c";
    for wrong in [
        Confirm {
            pairing_id: other.parse()?,
            ..cmd
        },
        Confirm {
            preview_id: other.parse()?,
            ..cmd
        },
        Confirm {
            confirm: false,
            ..cmd
        },
    ] {
        assert!(approval.consume(owner, &wrong, None, now).is_err());
    }
    assert_eq!(approval.consume(owner, &cmd, None, now)?, &preview);
    assert_eq!(
        approval.consume(owner, &cmd, None, now),
        Err(TransitionError::Confirmation)
    );
    assert!(
        issue()?
            .consume(owner, &cmd, None, preview.expires_at)
            .is_err()
    );
    let wrong_label = Start {
        device_name: "Different device".to_owned(),
    };
    assert!(Approval::issue(owner, &wrong_label, &pending, &lookup, preview.clone(), now).is_err());
    let changed = Preview {
        code: "55555555".parse()?,
        replace: None,
    };
    assert!(Approval::issue(owner, &start, &pending, &changed, preview.clone(), now).is_err());
    let late = Previewed {
        expires_at: "2027-04-12T12:30:00.000Z".parse()?,
        ..preview
    };
    assert!(Approval::issue(owner, &start, &pending, &lookup, late, now).is_err());
    Ok(())
}

#[test]
fn installation_replacement_requires_the_same_previewed_binding() -> Result {
    let owner = context()?;
    let start = load!(EnrollmentRequest, "enrollment-request.start", PairingStart);
    let pending = load!(EnrollmentReply, "enrollment-reply.pending", PairingPending);
    let lookup = load!(OwnerRequest, "owner-request.replace", PairingPreview);
    let preview = load!(OwnerReply, "owner-reply.replacement", PairingPreviewed);
    let other = load!(OwnerRequest, "owner-request.revoke", Revoke);
    let old = lookup.replace.ok_or("old installation")?;
    assert_eq!(old.device_id, other.device_id);
    assert_ne!(old.agent_id, other.agent_id);
    let cmd = Confirm {
        pairing_id: preview.pairing_id,
        preview_id: preview.preview_id,
        confirm: true,
    };
    let now = "2027-04-12T12:20:00.000Z".parse()?;
    let mut approval = Approval::issue(owner, &start, &pending, &lookup, preview, now)?;
    assert!(approval.consume(owner, &cmd, None, now).is_err());
    assert!(approval.consume(owner, &cmd, Some(other), now).is_err());
    assert_eq!(
        approval.consume(owner, &cmd, Some(old), now)?.replace,
        Some(old)
    );
    Ok(())
}

#[test]
fn no_stale_heartbeat_can_keep_an_old_control_online() -> Result {
    let register = load!(ControlRequest, "control-request.register", Register);
    let reply = load!(ControlReply, "control-reply.registered", Registered);
    let ping = load!(ControlRequest, "control-request.ping", Heartbeat);
    let metrics = load!(ControlRequest, "control-request.metrics", Heartbeat);
    let received = load!(ControlReply, "control-reply.received", Received);
    let now = Duration::from_secs;
    let mut presence = Presence::start(register.binding, &register, reply, now(0))?;
    presence.accept(&ping, now(29))?;
    assert_eq!(presence.accept(&metrics, now(58))?, received);
    let newer = Heartbeat {
        seq: SequenceNumber::new(3),
        ..ping
    };
    let other = "e216132b-19b9-4813-a1fb-7f4fe9c3d31d";
    for control in [
        Control {
            boot_id: other.parse()?,
            ..ping.control
        },
        Control {
            control_id: other.parse()?,
            ..ping.control
        },
        Control {
            binding: Binding {
                agent_id: other.parse()?,
                ..register.binding
            },
            ..ping.control
        },
        Control {
            binding: Binding {
                device_id: other.parse()?,
                ..register.binding
            },
            ..ping.control
        },
    ] {
        let stale = Heartbeat { control, ..newer };
        assert_eq!(
            presence.accept(&stale, now(1000)),
            Err(TransitionError::Mismatch)
        );
    }
    assert_eq!(
        presence.accept(&ping, now(67)),
        Err(TransitionError::Sequence)
    );
    assert_eq!(
        presence.accept(&metrics, now(75)),
        Err(TransitionError::Sequence)
    );
    assert!(presence.is_online(now(147)));
    assert_eq!(
        presence.accept(&newer, now(148)),
        Err(TransitionError::Expired)
    );
    assert!(!presence.is_online(now(100)));
    Ok(())
}

#[test]
fn registration_mismatch_known_loss_clock_reversal_and_non_negotiated_metrics() -> Result {
    let mut register = load!(ControlRequest, "control-request.register", Register);
    let reply = load!(ControlReply, "control-reply.registered", Registered);
    let ping = load!(ControlRequest, "control-request.metrics", Heartbeat);
    let foreign = Binding {
        agent_id: "e216132b-19b9-4813-a1fb-7f4fe9c3d31d".parse()?,
        ..register.binding
    };
    assert!(Presence::start(foreign, &register, reply, Duration::ZERO).is_err());
    assert!(Presence::start(register.binding, &register, reply, Duration::MAX).is_err());
    register.supports_metrics = false;
    let mut p = Presence::start(register.binding, &register, reply, Duration::ZERO)?;
    assert_eq!(
        p.accept(&ping, Duration::from_secs(89)),
        Err(TransitionError::Metrics)
    );
    assert!(!p.is_online(Duration::from_secs(90)));
    for stop in [true, false] {
        let mut p = Presence::start(register.binding, &register, reply, Duration::from_secs(1))?;
        if stop {
            p.stop()
        } else {
            assert!(!p.is_online(Duration::ZERO))
        }
        assert_eq!(
            p.accept(&ping, Duration::from_secs(2)),
            Err(TransitionError::Expired)
        );
    }
    Ok(())
}
