//! Commit intent, withdrawal and recovery must preserve evidence.
use dn7_protocol::{
    transfer::v1::{
        Body, Direction, Grant, Interruption, Machine, Operation, Outcome, Phase, Report,
        TransitionError, decode_control,
    },
    types::{ByteCount, SequenceNumber},
};
type Test = Result<(), Box<dyn std::error::Error>>;

fn grant(op: Operation, size: u64) -> Result<Grant, Box<dyn std::error::Error>> {
    let msg = decode_control(
        Direction::Down,
        include_bytes!("../../../contracts/transfer/v1/fixtures/valid/down.granted.json"),
    )?;
    let Body::Granted(mut g) = msg.body else {
        return Err("expected grant".into());
    };
    g.operation = op;
    g.max_bytes = ByteCount::new(size);
    Ok(g)
}
fn report(g: &Grant, n: u64, phase: Phase, bytes: u64) -> Report {
    Report {
        transfer_id: g.transfer_id,
        lease_id: g.lease_id,
        sequence: SequenceNumber::new(n),
        phase,
        confirmed_bytes: ByteCount::new(bytes),
        cleanup_pending: phase == Phase::Committing,
    }
}
fn streaming(g: &Grant) -> Result<Machine, TransitionError> {
    let mut m = Machine::new(g.clone())?;
    let start = report(g, 1, Phase::Streaming, 0);
    assert_eq!(m.record(start)?, Outcome::Applied);
    assert_eq!(m.record(start)?, Outcome::Duplicate);
    Ok(m)
}

#[test]
fn commit_is_a_durable_barrier_for_zero_cross_block_and_full_width_uploads() -> Test {
    for bytes in [0, 1, 65535, 65536, 65537, u64::MAX] {
        let g = grant(Operation::Upload, bytes)?;
        let mut m = streaming(&g)?;
        let baseline = m.status();
        assert!(m.record(report(&g, 2, Phase::Succeeded, bytes)).is_err());
        assert!(m.record(report(&g, 2, Phase::Uncertain, bytes)).is_err());
        if bytes > 0 {
            assert_eq!(
                m.record(report(&g, 2, Phase::Committing, bytes - 1)),
                Err(TransitionError::Progress)
            );
        }
        assert_eq!(m.status(), baseline);
        let commit = report(&g, 2, Phase::Committing, bytes);
        assert_eq!(m.record(commit)?, Outcome::Applied);
        assert_eq!(m.record(commit)?, Outcome::Duplicate);
        let mut failed = m.clone();
        failed.record(report(&g, 3, Phase::Failed, bytes))?;
        assert_eq!(failed.status().phase, Phase::Failed);
        assert!(m.record(report(&g, 3, Phase::Cancelled, bytes)).is_err());
        let done = report(&g, 3, Phase::Succeeded, bytes);
        m.record(done)?;
        assert_eq!(m.record(done)?, Outcome::Duplicate);
        assert_eq!(m.interrupt(Interruption::Cancel).phase, Phase::Succeeded);
        assert_eq!(Machine::restore(g, m.status())?.status(), m.status());
    }
    Ok(())
}

#[test]
fn cancellation_disconnect_or_restart_after_publication_intent_are_uncertain() -> Test {
    let g = grant(Operation::Upload, 4096)?;
    let mut m = streaming(&g)?;
    let publish = report(&g, 2, Phase::Committing, 4096);
    m.record(publish)?;
    let mut after_restart = Machine::restore(g.clone(), m.status())?;
    for stopped in [&mut m, &mut after_restart] {
        let uncertain = stopped.interrupt(Interruption::Cancel);
        assert_eq!(uncertain.phase, Phase::Uncertain);
        assert!(uncertain.cleanup_pending);
        assert_eq!(stopped.interrupt(Interruption::Lost), uncertain);
        assert!(stopped.record(publish).is_err());
        for phase in [
            Phase::Cancelled,
            Phase::Succeeded,
            Phase::Failed,
            Phase::Streaming,
            Phase::Committing,
        ] {
            assert!(stopped.record(report(&g, 3, phase, 4096)).is_err());
        }
        assert_eq!(stopped.status(), uncertain);
        assert_eq!(Machine::restore(g.clone(), uncertain)?.status(), uncertain);
    }
    Ok(())
}

#[test]
fn lost_before_commit_never_exposes_a_publication_or_reopens_work() -> Test {
    let g = grant(Operation::Upload, 19)?;
    let mut m = streaming(&g)?;
    m.record(report(&g, 2, Phase::Streaming, 15))?;
    let mut recovered = Machine::restore(g.clone(), m.status())?;
    assert_eq!(recovered.status().phase, Phase::Failed);
    assert!(
        recovered
            .record(report(&g, 3, Phase::Committing, 19))
            .is_err()
    );
    let cancelled = m.interrupt(Interruption::Cancel);
    assert_eq!(cancelled.phase, Phase::Cancelled);
    assert!(cancelled.cleanup_pending);
    assert_eq!(cancelled.confirmed_bytes.get(), 15);
    assert!(m.record(report(&g, 3, Phase::Committing, 19)).is_err());
    Ok(())
}

#[test]
fn replay_regression_wrong_lease_and_cross_task_reports_have_no_side_effect() -> Test {
    let g = grant(Operation::Download, 4096)?;
    let mut machine = streaming(&g)?;
    machine.record(report(&g, 2, Phase::Streaming, 2048))?;
    let before = machine.status();
    let mut wrong = report(&g, 3, Phase::Succeeded, 4096);
    wrong.lease_id = "cf891829-5651-48ca-8d48-8bb9e566f7ce".parse()?;
    let mut another = report(&g, 3, Phase::Succeeded, 4096);
    another.transfer_id = "cf891829-5651-48ca-8d48-8bb9e566f7ce".parse()?;
    for bad in [
        wrong,
        another,
        report(&g, 2, Phase::Streaming, 4096),
        report(&g, 4, Phase::Succeeded, 4096),
        report(&g, 3, Phase::Streaming, 0),
        report(&g, 3, Phase::Committing, 4096),
        report(&g, 3, Phase::Succeeded, 4097),
    ] {
        assert!(machine.record(bad).is_err());
        assert_eq!(machine.status(), before);
    }
    machine.record(report(&g, 3, Phase::Succeeded, 4096))?;
    Ok(())
}

#[test]
fn listing_cannot_charge_file_bytes_create_a_temporary_file_or_enter_commit() -> Test {
    let g = grant(Operation::List, 0)?;
    let mut m = streaming(&g)?;
    assert!(m.record(report(&g, 2, Phase::Succeeded, 1)).is_err());
    assert!(m.record(report(&g, 2, Phase::Committing, 0)).is_err());
    let mut done = report(&g, 2, Phase::Succeeded, 0);
    done.cleanup_pending = true;
    assert!(m.record(done).is_err());
    done.cleanup_pending = false;
    m.record(done)?;
    assert_eq!(m.status().phase, Phase::Succeeded);
    Ok(())
}

#[test]
fn independent_tasks_and_stale_snapshots_do_not_interfere() -> Test {
    let a = grant(Operation::Upload, 2048)?;
    let mut b = a.clone();
    b.transfer_id = "cf891829-5651-48ca-8d48-8bb9e566f7ce".parse()?;
    let mut first = streaming(&a)?;
    let mut second = streaming(&b)?;
    assert!(Machine::restore(b.clone(), first.status()).is_err());
    first.interrupt(Interruption::Cancel);
    second.record(report(&b, 2, Phase::Committing, 2048))?;
    second.record(report(&b, 3, Phase::Succeeded, 2048))?;
    assert_eq!(first.status().phase, Phase::Cancelled);
    assert_eq!(second.status().phase, Phase::Succeeded);
    Ok(())
}

#[test]
fn replay_does_not_extend_lease_or_grant_a_fresh_time_budget() -> Test {
    use dn7_protocol::transfer::v1::{AuthorityLease, RelayLease};
    use std::time::Duration;
    let s = Duration::from_secs;
    let grant = grant(Operation::Download, 1)?;
    let mut relay = RelayLease::new(&grant, s(0), s(2))?;
    let mut authority = AuthorityLease::new(&grant, s(10))?;
    let id = "1b33b31f-499d-4d6d-a7b7-343be5b24454".parse()?;
    let other = "727b524a-0bd4-4a75-b1bc-832063c97095".parse()?;
    let first = relay.begin(id, s(20))?;
    assert_eq!(first.renewal_sequence.get(), 1);
    assert!(relay.begin(other, s(21)).is_err());
    let reply = authority.renew(id, first, s(30), grant.lease_ttl_ms)?;
    assert_eq!(authority.expires(), s(90));
    assert!(
        authority
            .renew(other, first, s(31), grant.lease_ttl_ms)
            .is_err()
    );
    assert_eq!(relay.begin(id, s(22))?, first);
    let retry = authority.renew(id, first, s(33), grant.lease_ttl_ms)?;
    assert_eq!(retry.lease_ttl_ms.get(), 57000);
    assert_eq!(authority.expires(), s(90));
    relay.accept(id, retry, s(24))?;
    assert_eq!(relay.expires(), s(77));
    assert!(relay.accept(id, reply, s(25)).is_err());
    let second = relay.begin(other, s(40))?;
    assert_eq!(second.renewal_sequence.get(), 2);
    assert!(relay.accept(other, reply, s(41)).is_err());
    let second_reply = authority.renew(other, second, s(50), grant.lease_ttl_ms)?;
    assert!(
        authority
            .renew(id, first, s(52), grant.lease_ttl_ms)
            .is_err()
    );
    assert_eq!(authority.expires(), s(110));
    relay.accept(other, second_reply, s(42))?;
    assert_eq!(relay.expires(), s(100));
    assert!(relay.check(s(100)).is_err());
    assert!(relay.check(s(99)).is_err());
    Ok(())
}

#[test]
fn revocation_generation_change_and_clock_regression_cannot_revive_a_file_task() -> Test {
    use dn7_protocol::transfer::v1::{AuthorityLease, Lease, RelayLease};
    use std::time::Duration;
    let s = Duration::from_secs;
    let grant = grant(Operation::Upload, 0)?;
    let mut authority = AuthorityLease::new(&grant, s(0))?;
    let id = "1b33b31f-499d-4d6d-a7b7-343be5b24454".parse()?;
    let mut relay = RelayLease::new(&grant, s(0), s(0))?;
    let first = relay.begin(id, s(20))?;
    let reply = authority.renew(id, first, s(21), grant.lease_ttl_ms)?;
    let mut expired = RelayLease::new(&grant, s(0), s(0))?;
    expired.begin(id, s(20))?;
    assert!(expired.accept(id, reply, s(60)).is_err());
    let ids = Lease {
        transfer_id: grant.transfer_id,
        lease_id: grant.lease_id,
    };
    assert!(!relay.revoke(Lease {
        lease_id: "825d1b2e-c133-4016-a0e3-3a5ea409798e".parse()?,
        ..ids
    }));
    assert!(relay.revoke(ids));
    assert!(relay.accept(id, reply, s(23)).is_err());
    assert!(relay.begin(id, s(25)).is_err());
    authority.stop();
    assert!(
        authority
            .renew(id, first, s(22), grant.lease_ttl_ms)
            .is_err()
    );
    let mut fresh = RelayLease::new(&grant, s(0), s(10))?;
    assert!(fresh.check(s(9)).is_err());
    assert!(fresh.check(s(11)).is_err());
    assert!(RelayLease::new(&grant, Duration::MAX, Duration::MAX).is_err());
    let mut wrong = first;
    wrong.renewal_sequence = SequenceNumber::new(2);
    let mut generation = AuthorityLease::new(&grant, s(0))?;
    assert!(
        generation
            .renew(id, wrong, s(10), grant.lease_ttl_ms)
            .is_err()
    );
    assert_eq!(generation.expires(), s(60));
    Ok(())
}
