//! Independent control generations and clocks for one standby allocation.
use dn7_protocol::route::v1::{
    Authority, Direction, LEASE_MS, Lease, Renew, Renewed, Route, StateError, decode,
};
use dn7_types::{RequestId, SequenceNumber};
use std::{num::NonZeroU32, time::Duration};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn route() -> Result<Route> {
    let frame =
        include_bytes!("../../../contracts/route/v1/fixtures/valid/agent-down.assigned.json");
    decode(Direction::AgentDown, frame)?
        .body
        .route()
        .ok_or_else(|| "assignment".into())
}

fn id(n: u8) -> Result<RequestId> {
    Ok(format!("7bb9f7c1-6032-4947-9ed7-0000000002{n:02}").parse()?)
}

const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn ready(route: Route) -> Result<Authority> {
    let mut auth = Authority::new(route, ms(0))?;
    auth.redeem(route, ms(1_000))?;
    auth.confirm(route, ms(2_000))?;
    Ok(auth)
}

fn renewal(route: Route, n: u64) -> Renew {
    Renew {
        route,
        sequence: SequenceNumber::new(n),
    }
}

fn reply(request: Renew) -> Renewed {
    Renewed {
        route: request.route,
        sequence: request.sequence,
        ttl_ms: LEASE_MS,
    }
}

#[test]
fn one_redemption_and_one_confirmation_in_order() -> Result {
    let r = route()?;
    let mut a = Authority::new(r, ms(40))?;
    assert_eq!(a.route(), r);
    assert_eq!(a.expires(), ms(10_040));
    assert!(!a.ready(ms(40)));
    assert_eq!(a.confirm(r, ms(41)), Err(StateError::State));
    assert_eq!(a.renew(renewal(r, 1), ms(42)), Err(StateError::State));
    a.redeem(r, ms(10_039))?;
    assert_eq!(a.expires(), ms(20_039));
    assert!(!a.ready(ms(10_039)));
    assert_eq!(a.redeem(r, ms(10_040)), Err(StateError::State));
    assert_eq!(a.refresh(renewal(r, 1), ms(10_050)), Err(StateError::State));
    a.confirm(r, ms(20_038))?;
    assert_eq!(a.expires(), ms(60_040));
    assert!(a.ready(ms(20_038)));
    assert_eq!(a.confirm(r, ms(20_040)), Err(StateError::State));
    assert_eq!(a.redeem(r, ms(20_041)), Err(StateError::State));
    assert_eq!(a.expires(), ms(60_040));
    Ok(())
}

#[test]
fn ticket_proof_and_both_legs_have_exclusive_deadlines() -> Result {
    let r = route()?;
    let mut a = Authority::new(r, ms(0))?;
    assert_eq!(a.redeem(r, ms(10_000)), Err(StateError::Inactive));
    assert_eq!(a.redeem(r, ms(5)), Err(StateError::Inactive));
    let mut a = Authority::new(r, ms(0))?;
    a.redeem(r, ms(5))?;
    assert_eq!(a.confirm(r, ms(10_005)), Err(StateError::Inactive));
    assert_eq!(a.confirm(r, ms(6)), Err(StateError::Inactive));
    let mut a = ready(r)?;
    a.renew(renewal(r, 1), ms(30_000))?;
    assert_eq!(a.expires(), ms(60_000));
    assert!(!a.ready(ms(60_000)));
    assert!(a.refresh(renewal(r, 1), ms(60_000)).is_err());
    let mut a = ready(r)?;
    a.refresh(renewal(r, 1), ms(30_000))?;
    assert_eq!(a.expires(), ms(61_000));
    assert!(!a.ready(ms(61_000)));
    assert!(a.renew(renewal(r, 1), ms(61_000)).is_err());
    Ok(())
}

#[test]
fn generation_identity_and_stale_callbacks_cannot_transfer_a_route() -> Result {
    let r = route()?;
    let mut changes = [r; 10];
    changes[0].control.binding.device_id = id(0)?.to_string().parse()?;
    changes[1].control.binding.agent_id = id(1)?.to_string().parse()?;
    changes[2].control.boot_id = id(2)?.to_string().parse()?;
    changes[3].control.control_id = id(3)?.to_string().parse()?;
    changes[4].route_id = id(4)?.into();
    changes[5].route_epoch = SequenceNumber::new(r.route_epoch.get() + 1);
    changes[6].relay_id = id(6)?.to_string().parse()?;
    changes[7].instance_id = id(7)?.into();
    changes[8].relay_control_id = id(8)?.into();
    changes[9].peer_id = id(9)?.into();
    for other in changes {
        let mut a = Authority::new(r, ms(0))?;
        assert_eq!(a.redeem(other, ms(1)), Err(StateError::Unmatched));
        a.redeem(r, ms(2))?;
        assert_eq!(a.confirm(other, ms(3)), Err(StateError::Unmatched));
        a.confirm(r, ms(4))?;
        assert_eq!(
            a.refresh(renewal(other, 1), ms(6)),
            Err(StateError::Unmatched)
        );
        assert_eq!(
            a.renew(renewal(other, 1), ms(6)),
            Err(StateError::Unmatched)
        );
        assert_eq!(a.expires(), ms(60_000));
        let mut client = Lease::new(r, LEASE_MS, ms(0), ms(1))?;
        client.begin(id(10)?, ms(30_000))?;
        assert_eq!(
            client.accept(id(10)?, reply(renewal(other, 1)), ms(30_010)),
            Err(StateError::Unmatched)
        );
        assert_eq!(client.expires(), ms(60_000));
    }
    Ok(())
}

#[test]
fn renewal_sequences_are_consecutive_and_independent() -> Result {
    let r = route()?;
    let mut a = ready(r)?;
    for n in [0, 2, u64::MAX] {
        assert_eq!(
            a.refresh(renewal(r, n), ms(15_000)),
            Err(StateError::Unmatched)
        );
    }
    assert_eq!(a.refresh(renewal(r, 1), ms(30_000))?, reply(renewal(r, 1)));
    assert_eq!(
        a.refresh(renewal(r, 1), ms(30_001)),
        Err(StateError::Unmatched)
    );
    assert_eq!(
        a.renew(renewal(r, 2), ms(30_002)),
        Err(StateError::Unmatched)
    );
    a.renew(renewal(r, 1), ms(30_003))?;
    assert_eq!(a.expires(), ms(90_000));
    a.refresh(renewal(r, 2), ms(65_000))?;
    assert_eq!(a.expires(), ms(90_003));
    a.renew(renewal(r, 2), ms(65_001))?;
    assert_eq!(a.expires(), ms(125_000));
    Ok(())
}

#[test]
fn client_counts_transit_and_keeps_the_old_deadline_in_flight() -> Result {
    let r = route()?;
    let mut l = Lease::new(r, LEASE_MS, ms(30), ms(4_000))?;
    assert_eq!(l.route(), r);
    assert_eq!(l.renew_at(), ms(30_030));
    assert_eq!(l.expires(), ms(60_030));
    let n = l.begin(id(1)?, l.renew_at())?;
    assert_eq!(n, renewal(r, 1));
    assert_eq!(l.begin(id(2)?, ms(30_031)), Err(StateError::Unmatched));
    assert_eq!(
        l.accept(id(2)?, reply(n), ms(31_000)),
        Err(StateError::Unmatched)
    );
    assert_eq!(
        l.accept(id(1)?, reply(renewal(r, 2)), ms(31_001)),
        Err(StateError::Unmatched)
    );
    assert_eq!(l.expires(), ms(60_030));
    l.accept(id(1)?, reply(n), ms(32_000))?;
    assert_eq!(l.renew_at(), ms(60_030));
    assert_eq!(l.expires(), ms(90_030));
    assert_eq!(l.begin(id(1)?, ms(32_001)), Err(StateError::Unmatched));
    assert_eq!(
        l.accept(id(1)?, reply(n), ms(32_002)),
        Err(StateError::Unmatched)
    );
    let next = l.begin(id(2)?, ms(60_030))?;
    assert_eq!(next, renewal(r, 2));
    assert_eq!(
        l.accept(id(2)?, reply(next), ms(90_030)),
        Err(StateError::Inactive)
    );
    assert_eq!(l.check(ms(60_040)), Err(StateError::Inactive));
    Ok(())
}

#[test]
fn replacement_and_cancellation_win_over_a_late_valid_reply() -> Result {
    let r = route()?;
    let mut old = ready(r)?;
    let mut l = Lease::new(r, LEASE_MS, ms(0), ms(1_000))?;
    let request = l.begin(id(1)?, ms(30_000))?;
    let response = old.refresh(request, ms(30_001))?;
    let replacement = Route {
        route_id: id(2)?.into(),
        route_epoch: SequenceNumber::new(r.route_epoch.get() + 1),
        ..r
    };
    old.stop();
    l.stop();
    let mut fresh = Authority::new(replacement, ms(30_002))?;
    assert_eq!(
        l.accept(id(1)?, response, ms(30_003)),
        Err(StateError::Inactive)
    );
    assert_eq!(old.renew(request, ms(30_004)), Err(StateError::Inactive));
    assert_eq!(fresh.redeem(r, ms(30_005)), Err(StateError::Unmatched));
    fresh.redeem(replacement, ms(30_006))?;
    fresh.stop();
    assert_eq!(
        fresh.confirm(replacement, ms(30_007)),
        Err(StateError::Inactive)
    );
    assert!(!fresh.ready(ms(30_008)));
    Ok(())
}

#[test]
fn invalid_clocks_overflow_and_stale_shortened_replies_fail_closed() -> Result {
    let r = route()?;
    assert!(Authority::new(r, Duration::MAX).is_err());
    assert!(Lease::new(r, LEASE_MS, Duration::MAX, Duration::MAX).is_err());
    assert!(Lease::new(r, LEASE_MS, ms(1), ms(0)).is_err());
    assert!(Lease::new(r, LEASE_MS, ms(2), ms(60_002)).is_err());
    let zero = Route {
        route_epoch: SequenceNumber::new(0),
        ..r
    };
    assert!(Authority::new(zero, ms(0)).is_err());
    assert!(Lease::new(zero, LEASE_MS, ms(0), ms(1)).is_err());
    assert!(Lease::new(r, NonZeroU32::MAX, ms(1), ms(1)).is_err());
    let mut a = ready(r)?;
    assert!(!a.ready(ms(1_999)));
    assert!(!a.ready(ms(2_001)));
    let mut l = Lease::new(r, LEASE_MS, ms(0), ms(10))?;
    let n = l.begin(id(1)?, ms(30_000))?;
    let short = Renewed {
        ttl_ms: NonZeroU32::MIN,
        ..reply(n)
    };
    assert_eq!(
        l.accept(id(1)?, short, ms(30_001)),
        Err(StateError::Inactive)
    );
    assert_eq!(l.check(ms(31_000)), Err(StateError::Inactive));
    Ok(())
}
