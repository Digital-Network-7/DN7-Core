//! Relay authorization under delayed, repeated and reordered control traffic.

use std::{error::Error, num::NonZeroU32, time::Duration};

use dn7_protocol::v1::{
    Reason,
    control::{Renew, Renewed, Revoked},
    lease::{LeaseError, RelayLease},
};
use dn7_types::{SequenceNumber, SessionId, SessionLeaseId};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

const SESSION: &str = "14864f18-6003-4325-b558-500202e27a0d";
const LEASE: &str = "3a4ecf37-5432-4801-bdbc-fc5db5e809f0";
const FIRST: &str = "876b195b-905c-4041-81f7-dc2b55ae9079";
const SECOND: &str = "8f915090-c622-4952-891e-4a638fb671ad";

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn grant(sent_at: Duration, now: Duration) -> TestResult<RelayLease> {
    Ok(RelayLease::new(
        SESSION.parse()?,
        LEASE.parse()?,
        NonZeroU32::try_from(1_000_u32)?,
        sent_at,
        now,
    )?)
}

fn response(request: &Renew) -> TestResult<Renewed> {
    Ok(Renewed {
        session_id: request.session_id,
        session_lease_id: request.session_lease_id,
        renew_seq: request.renew_seq,
        lease_ttl_ms: NonZeroU32::try_from(1_000_u32)?,
    })
}

#[test]
fn grant_and_renewal_both_charge_network_delay() -> TestResult {
    let mut initial = grant(ms(100), ms(130))?;
    initial.check(ms(1_099))?;
    assert_eq!(initial.check(ms(1_100)), Err(LeaseError::Expired));
    assert!(grant(ms(100), ms(1_100)).is_err());

    let mut lease = grant(ms(100), ms(130))?;
    let id = FIRST.parse()?;
    let request = lease.begin_renewal(id, ms(500))?;
    assert_eq!(request.session_id, SESSION.parse::<SessionId>()?);
    assert_eq!(request.session_lease_id, LEASE.parse::<SessionLeaseId>()?);
    assert_eq!(request.renew_seq, SequenceNumber::new(1));
    let mut reply = response(&request)?;
    lease.accept_renewal(id, &reply, ms(900))?;
    reply.lease_ttl_ms = NonZeroU32::MAX;
    assert_eq!(
        lease.accept_renewal(id, &reply, ms(950)),
        Err(LeaseError::UnexpectedRenewal)
    );
    lease.check(ms(1_499))?;
    assert_eq!(lease.check(ms(1_500)), Err(LeaseError::Expired));
    Ok(())
}

#[test]
fn only_the_latest_matching_request_and_sequence_can_extend_a_lease() -> TestResult {
    let mut lease = grant(ms(100), ms(130))?;
    let (first, second) = (FIRST.parse()?, SECOND.parse()?);
    let old = response(&lease.begin_renewal(first, ms(200))?)?;
    assert!(lease.begin_renewal(first, ms(250)).is_err());
    let mut current = response(&lease.begin_renewal(second, ms(300))?)?;
    assert_eq!(current.renew_seq, SequenceNumber::new(2));
    for (id, reply) in [(first, &old), (second, &old), (first, &current)] {
        assert_eq!(
            lease.accept_renewal(id, reply, ms(400)),
            Err(LeaseError::UnexpectedRenewal)
        );
    }
    current.renew_seq = SequenceNumber::new(3);
    assert_eq!(
        lease.accept_renewal(second, &current, ms(400)),
        Err(LeaseError::UnexpectedRenewal)
    );
    current.renew_seq = SequenceNumber::new(2);
    lease.accept_renewal(second, &current, ms(400))?;
    lease.check(ms(1_299))?;
    Ok(())
}

#[test]
fn both_ids_must_match_for_renewal_and_revocation() -> TestResult {
    let mut lease = grant(ms(100), ms(130))?;
    let id = FIRST.parse()?;
    let mut reply = response(&lease.begin_renewal(id, ms(200))?)?;
    for (session, lease_id) in [(SECOND, LEASE), (SESSION, SECOND)] {
        reply.session_id = session.parse()?;
        reply.session_lease_id = lease_id.parse()?;
        assert_eq!(
            lease.accept_renewal(id, &reply, ms(250)),
            Err(LeaseError::WrongLease)
        );
        let event = Revoked {
            session_id: reply.session_id,
            session_lease_id: reply.session_lease_id,
            reason: Reason::Revoked,
        };
        assert_eq!(lease.revoke(&event), Err(LeaseError::WrongLease));
    }
    reply.session_id = SESSION.parse()?;
    reply.session_lease_id = LEASE.parse()?;
    lease.accept_renewal(id, &reply, ms(300))?;
    Ok(())
}

#[test]
fn neither_deadline_can_be_crossed_even_without_a_timer_tick() -> TestResult {
    for (ttl, received_at) in [(1_000_u32, 1_100), (100, 600)] {
        let mut lease = grant(ms(100), ms(130))?;
        let id = FIRST.parse()?;
        let mut reply = response(&lease.begin_renewal(id, ms(500))?)?;
        reply.lease_ttl_ms = NonZeroU32::try_from(ttl)?;
        assert_eq!(
            lease.accept_renewal(id, &reply, ms(received_at)),
            Err(LeaseError::Expired)
        );
        assert_eq!(lease.check(ms(500)), Err(LeaseError::Expired));
        assert!(lease.begin_renewal(SECOND.parse()?, ms(501)).is_err());
    }
    Ok(())
}

#[test]
fn a_timed_out_request_cannot_extend_the_previous_deadline() -> TestResult {
    let mut lease = grant(ms(100), ms(130))?;
    let id = FIRST.parse()?;
    let reply = response(&lease.begin_renewal(id, ms(500))?)?;
    assert!(lease.discard_renewal(SECOND.parse()?).is_err());
    lease.discard_renewal(id)?;
    assert_eq!(
        lease.accept_renewal(id, &reply, ms(800)),
        Err(LeaseError::UnexpectedRenewal)
    );
    lease.check(ms(1_099))?;
    assert_eq!(lease.check(ms(1_100)), Err(LeaseError::Expired));
    Ok(())
}

#[test]
fn revocation_wins_even_if_a_success_is_in_flight() -> TestResult {
    let mut lease = grant(ms(100), ms(130))?;
    let id = FIRST.parse()?;
    let reply = response(&lease.begin_renewal(id, ms(500))?)?;
    let event = Revoked {
        session_id: reply.session_id,
        session_lease_id: reply.session_lease_id,
        reason: Reason::Revoked,
    };
    lease.revoke(&event)?;
    lease.revoke(&event)?;
    assert_eq!(
        lease.accept_renewal(id, &reply, ms(600)),
        Err(LeaseError::Revoked)
    );
    assert_eq!(lease.check(ms(600)), Err(LeaseError::Revoked));
    assert!(lease.begin_renewal(SECOND.parse()?, ms(600)).is_err());
    Ok(())
}

#[test]
fn untrustworthy_time_disables_the_lease() -> TestResult {
    assert!(grant(ms(100), ms(99)).is_err());
    assert!(grant(Duration::MAX, Duration::MAX).is_err());
    let mut lease = grant(ms(100), ms(130))?;
    assert_eq!(lease.check(ms(129)), Err(LeaseError::ClockRegression));
    assert_eq!(lease.check(ms(131)), Err(LeaseError::ClockRegression));

    let start = Duration::MAX - ms(1_000);
    let mut lease = grant(start, start)?;
    let id = FIRST.parse()?;
    let reply = response(&lease.begin_renewal(id, start + ms(1))?)?;
    assert_eq!(
        lease.accept_renewal(id, &reply, start + ms(2)),
        Err(LeaseError::DeadlineOverflow)
    );
    assert_eq!(
        lease.check(start + ms(3)),
        Err(LeaseError::DeadlineOverflow)
    );
    Ok(())
}
