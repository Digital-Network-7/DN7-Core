//! Cumulative accounting uses committed snapshots, never arrival order.
use dn7_protocol::{
    metering::v1::{
        self as v1, Allocation, Body, Change, Delta, Direction, Report, SettlementError::*,
    },
    types::{ByteCount as N, SequenceNumber as Seq},
};
use std::{fs, path::Path};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn body(dir: Direction, name: &str) -> Result<Body> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../contracts/metering/v1/fixtures/valid")
        .join(format!("{name}.json"));
    Ok(v1::decode(dir, &fs::read(path)?)?.body)
}

fn snapshot() -> Result<Report> {
    match body(Direction::Up, "up.report")? {
        Body::Report(data) => Ok(data),
        _ => Err("expected report".into()),
    }
}

#[test]
fn cumulative_snapshots_ignore_duplicates_and_do_not_need_missing_intermediates() -> Result {
    let first = snapshot()?;
    assert_eq!(
        first.change_from(None),
        Ok(Change::Apply(Delta {
            up: 7,
            down: 11,
            high: 12
        }))
    );
    assert_eq!(first.change_from(Some(&first)), Ok(Change::Duplicate));
    let later = Report {
        sequence: Seq::new(10),
        up: N::new(13),
        down: N::new(20),
        high: N::new(18),
        ..first
    };
    assert_eq!(later.change_from(None), Err(Invalid));
    assert_eq!(first.change_from(Some(&later)), Ok(Change::Stale));
    assert_eq!(
        later.change_from(Some(&first)),
        Ok(Change::Apply(Delta {
            up: 6,
            down: 9,
            high: 6
        }))
    );
    assert_eq!(
        Report {
            sequence: first.sequence,
            ..later
        }
        .change_from(Some(&first)),
        Err(Conflict)
    );
    // A sequence is local to the exact authenticated task and allocation.
    let mut changed = later;
    changed.task.scope.control_id = "c0a1cafe-0707-4707-8707-000000000099".parse()?;
    assert_eq!(changed.change_from(Some(&first)), Err(Mismatch));
    assert_eq!(first.change_from(Some(&changed)), Err(Mismatch));
    Ok(())
}

#[test]
fn a_larger_total_cannot_hide_a_rollback_in_either_direction_or_speed_class() -> Result {
    let first = snapshot()?;
    for (up, down, high) in [(6, 20, 12), (30, 10, 20), (12, 13, 11), (7, 12, 14)] {
        let next = Report {
            sequence: Seq::new(2),
            up: N::new(up),
            down: N::new(down),
            high: N::new(high),
            ..first
        };
        assert_eq!(next.change_from(Some(&first)), Err(Conflict));
    }
    let over = Report {
        up: N::new(u64::MAX),
        ..first
    };
    assert_eq!(over.change_from(Some(&first)), Err(Invalid));
    assert_eq!(first.change_from(Some(&over)), Err(Invalid));
    Ok(())
}

#[test]
fn a_final_unknown_is_a_hold_only_proof_can_narrow_it() -> Result {
    let first = snapshot()?;
    let Body::Report(last) = body(Direction::Up, "up.final")? else {
        return Err("expected final".into());
    };
    assert_eq!(
        last.change_from(Some(&first)),
        Ok(Change::Apply(Delta {
            up: 0,
            down: 0,
            high: 0
        }))
    );
    let correction = Report {
        sequence: Seq::new(3),
        up: N::new(9),
        down: N::new(12),
        high: N::new(14),
        unknown_up: N::new(1),
        unknown_down: N::new(1),
        unknown_high: N::new(1),
        ..last
    };
    assert_eq!(
        correction.change_from(Some(&last)),
        Ok(Change::Apply(Delta {
            up: 2,
            down: 1,
            high: 2
        }))
    );
    for bad in [
        Report {
            sequence: Seq::new(3),
            ..last
        },
        Report {
            sequence: Seq::new(3),
            ..first
        },
        Report {
            up: N::new(12),
            ..correction
        },
        Report {
            down: N::new(14),
            ..correction
        },
        Report {
            high: N::new(13),
            ..correction
        },
        Report {
            up: N::new(11),
            down: N::new(13),
            high: N::new(18),
            ..correction
        },
    ] {
        assert_eq!(bad.change_from(Some(&last)), Err(Conflict));
    }
    let done = Report {
        sequence: Seq::new(4),
        up: N::new(10),
        high: N::new(15),
        unknown_up: N::new(0),
        unknown_down: N::new(0),
        unknown_high: N::new(0),
        ..correction
    };
    assert_eq!(
        done.change_from(Some(&correction)),
        Ok(Change::Apply(Delta {
            up: 1,
            down: 0,
            high: 1
        }))
    );
    assert_eq!(done.change_from(Some(&done)), Ok(Change::Duplicate));
    let reopened = Report {
        sequence: Seq::new(5),
        up: N::new(11),
        ..done
    };
    assert_eq!(reopened.change_from(Some(&done)), Err(Conflict));
    Ok(())
}

#[test]
fn a_new_lease_does_not_resize_or_reassign_a_share() -> Result {
    let Body::Granted(g) = body(Direction::Down, "down.granted")? else {
        return Err("grant".into());
    };
    let Body::Renewed(a) = body(Direction::Down, "down.renewed")? else {
        return Err("renewed".into());
    };
    assert!(g.allocation.same_share(&a));
    let mut changed = a.clone();
    changed.scope.instance_id = "c0a1cafe-0707-4707-8707-000000000099".parse()?;
    for other in [
        changed,
        Allocation {
            budget_ref: "other".into(),
            ..a.clone()
        },
        Allocation {
            plan_revision: Seq::new(8),
            ..a.clone()
        },
        Allocation {
            priority: 3,
            ..a.clone()
        },
        Allocation {
            bps: 31_000_000,
            ..a.clone()
        },
        Allocation {
            burst_bytes: N::new(1),
            ..a.clone()
        },
        Allocation {
            high_bytes: N::new(0),
            ..a.clone()
        },
        Allocation {
            overage: None,
            ..a.clone()
        },
    ] {
        other.validate()?;
        assert!(!g.allocation.same_share(&other))
    }
    Ok(())
}

#[test]
fn obey_both_clocks_and_exclude_both_deadlines() -> Result {
    use std::time::Duration;
    let Body::Granted(g) = body(Direction::Down, "down.granted")? else {
        return Err("grant".into());
    };
    let a = g.allocation;
    let ms = Duration::from_millis;
    let wall = "2026-12-23T02:12:15.000Z".parse()?;
    assert_eq!(a.remaining(ms(2), wall)?, ms(45_000));
    assert_eq!(a.remaining(ms(40_321), wall)?, ms(19_679));
    assert_eq!(a.remaining(ms(59_999), a.issued_at)?, ms(1));
    assert!(
        a.remaining(ms(0), "2026-12-23T02:11:59.999Z".parse()?)
            .is_err()
    );
    assert!(a.remaining(ms(0), a.expires_at).is_err());
    assert!(a.remaining(ms(60_000), a.issued_at).is_err());
    assert!(a.remaining(Duration::MAX, wall).is_err());
    Ok(())
}

#[test]
fn a_last_sequence_can_only_finish_fully_reconciled_work() -> Result {
    let first = snapshot()?;
    let last = Report {
        sequence: Seq::new(u64::MAX),
        ..first
    };
    assert_eq!(last.change_from(Some(&first)), Err(Invalid));
    let finalised = Report {
        final_report: true,
        ..last
    };
    assert_eq!(
        Report {
            unknown_down: N::new(1),
            ..finalised
        }
        .change_from(Some(&first)),
        Err(Invalid)
    );
    assert_eq!(
        finalised.change_from(Some(&first)),
        Ok(Change::Apply(Delta {
            up: 0,
            down: 0,
            high: 0
        }))
    );
    Ok(())
}
