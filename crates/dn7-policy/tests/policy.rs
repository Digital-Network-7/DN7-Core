//! The same decisions must hold for the Server, Agent and Relay.
#![allow(clippy::unwrap_used)]
use dn7_policy::{DAY, MAX_REVISION, MAX_TIME, bandwidth::TURNS, binding::*, networks::*};
use dn7_types::{DeviceId, RelayId, RequestId};
use std::{fmt::Debug, str::FromStr};

fn id<T: FromStr>(n: usize) -> T
where
    T::Err: Debug,
{
    format!("9a3203a7-8420-4a98-a97b-{n:012x}").parse().unwrap()
}
fn plan() -> Binding {
    let midnight = 18000 * DAY - 8 * 3600;
    Binding {
        device: id::<DeviceId>(11),
        revision: 3,
        current: Node {
            relay: id::<RelayId>(10),
            expires_at: Some(midnight + 2 * DAY + 15 * 3600),
        },
        successor: Some(Node {
            relay: id::<RelayId>(12),
            expires_at: None,
        }),
    }
}
#[test]
fn handover_runs_between_midnight_updates_and_offline_agents_catch_up() {
    let p = plan();
    let start = 18_000 * DAY - 8 * 3600;
    let at = start + 15 * 3600;
    assert_eq!(next_check(start - 1), Some(start));
    assert_eq!(next_check(start), Some(start + DAY));
    assert_eq!(p.wake_at(start - 1), Ok(Some(start)));
    assert_eq!(p.wake_at(start), Ok(Some(at)));
    assert_eq!(p.wake_at(at), Ok(Some(start + DAY)));
    assert_eq!(p.change_at(), Some(at));
    assert_eq!(p.action(p.device, at - 1), Ok(Action::Stay(id(10))));
    for time in [at, at + 1, at + 3 * DAY] {
        assert_eq!(p.action(p.device, time), Ok(Action::Confirm(id(12))))
    }
    assert_eq!(next_check(MAX_TIME), None);
    assert_eq!(next_check(u64::MAX), None);
    assert_eq!(p.action(p.device, 0), Err(InvalidBinding::Plan));
}
#[test]
fn no_successor_alerts_then_blocks_and_never_resurrects_a_retired_node() {
    let mut p = plan();
    p.successor = None;
    let end = p.current.expires_at.unwrap();
    assert_eq!(p.action(p.device, end - 2 * DAY), Ok(Action::Alert(id(10))));
    assert_eq!(p.action(p.device, end - 1), Ok(Action::Alert(id(10))));
    assert_eq!(p.action(p.device, end), Ok(Action::Block));
    p.current.expires_at = None;
    assert_eq!(p.action(p.device, end), Ok(Action::Stay(id(10))));
}
#[test]
fn a_binding_revision_has_exactly_one_payload_and_device() {
    let p = plan();
    assert_eq!(p.check(p.device, Some(p)), Ok(()));
    assert_eq!(p.check(id(800), None), Err(InvalidBinding::Device));
    let stale = InvalidBinding::Stale;
    assert_eq!(
        Binding { revision: 1, ..p }.check(p.device, Some(p)),
        Err(stale)
    );
    assert_eq!(
        Binding {
            successor: None,
            ..p
        }
        .check(p.device, Some(p)),
        Err(stale)
    );
    for invalid in [
        Binding { revision: 0, ..p },
        Binding {
            revision: MAX_REVISION + 1,
            ..p
        },
        Binding {
            successor: Some(p.current),
            ..p
        },
        Binding {
            current: Node {
                expires_at: None,
                ..p.current
            },
            ..p
        },
        Binding {
            successor: Some(Node {
                relay: id(90),
                expires_at: p.current.expires_at,
            }),
            ..p
        },
    ] {
        assert_eq!(invalid.check(p.device, None), Err(InvalidBinding::Plan));
    }
    let raw = serde_json::to_string(&p).unwrap();
    assert_eq!(serde_json::from_str::<Binding>(&raw).unwrap(), p);
    assert!(serde_json::from_str::<Binding>(&raw.replace(",\"expires_at\":null", "")).is_err());
    assert!(serde_json::from_str::<Binding>(&raw.replacen('{', "{\"revision\":3,", 1)).is_err());
}
fn net(n: usize, region: Region) -> Network {
    Network {
        id: id(n),
        region,
        created: n as u64,
    }
}
#[test]
fn quotas_are_independent_of_device_count_and_server_order() {
    use Region::*;
    use Status::*;
    let list = [
        net(7, Overseas),
        net(4, Mainland),
        net(5, Mainland),
        net(1, Overseas),
        net(8, Mainland),
        net(3, Overseas),
    ];
    let preferred = [id(7), id(5)];
    assert_eq!(
        decide(Tier::Free, &list, &preferred).unwrap(),
        [
            FrozenRegion,
            FrozenLimit,
            Eligible,
            FrozenRegion,
            FrozenLimit,
            FrozenRegion
        ]
    );
    assert_eq!(
        decide(Tier::Pro, &list, &preferred).unwrap(),
        [
            Eligible,
            FrozenLimit,
            Eligible,
            FrozenLimit,
            FrozenLimit,
            FrozenLimit
        ]
    );
    assert_eq!(
        decide(Tier::Ultra, &list, &preferred).unwrap(),
        [
            Eligible,
            Eligible,
            Eligible,
            Eligible,
            FrozenLimit,
            Eligible
        ]
    );
    assert_eq!(
        decide(Tier::Pro, &list, &[]).unwrap(),
        [
            FrozenLimit,
            FrozenLimit,
            FrozenLimit,
            Eligible,
            FrozenLimit,
            Eligible
        ]
    );
    for tier in [Tier::Free, Tier::Pro, Tier::Ultra] {
        for len in 0..=130 {
            let all = (1..=len)
                .rev()
                .map(|n| net(n, Mainland))
                .collect::<Vec<_>>();
            let decisions = decide(tier, &all, &[]).unwrap();
            assert_eq!(
                decisions.iter().filter(|d| **d == Eligible).count(),
                tier.limit().min(len)
            )
        }
    }
}
#[test]
fn foreign_only_downgrade_leaves_a_mainland_slot_free() {
    use Region::*;
    use Status::*;
    let nets = [net(1, Overseas), net(2, Overseas), net(3, Mainland)];
    assert_eq!(
        decide(Tier::Free, &nets[..2], &[]).unwrap(),
        [FrozenRegion, FrozenRegion]
    );
    assert_eq!(
        decide(Tier::Free, &nets, &[]).unwrap(),
        [FrozenRegion, FrozenRegion, Eligible]
    );
    assert_eq!(
        decide(Tier::Pro, &nets, &[id(3)]).unwrap(),
        [Eligible, FrozenLimit, Eligible]
    );
    assert_eq!(
        decide(Tier::Free, &nets, &[id(2), id(2)]),
        Err(PolicyError::Order)
    );
    assert_eq!(
        decide(Tier::Free, &nets, &[id(55)]),
        Err(PolicyError::Order)
    );
    assert_eq!(
        decide(Tier::Ultra, &[nets[0], nets[0]], &[]),
        Err(PolicyError::Inventory)
    );
}
#[test]
fn immediate_renewal_expiration_and_reminder_edges() {
    let now = 50 * DAY;
    for (delta, expect) in [
        (0, None),
        (1, Some(1)),
        (DAY, Some(1)),
        (DAY + 1, Some(3)),
        (3 * DAY, Some(3)),
        (3 * DAY + 1, Some(7)),
        (7 * DAY, Some(7)),
        (7 * DAY + 1, None),
    ] {
        assert_eq!(notice(now, now + delta), expect)
    }
    assert_eq!(notice(now, now - 1), None);
    for tier in [Tier::Free, Tier::Pro, Tier::Ultra] {
        let turns = TURNS.iter().filter(|p| **p == tier.priority()).count();
        assert_eq!(turns, 1 << (3 - tier.priority()));
        assert_eq!(
            tier.peak_bps(),
            if tier == Tier::Free {
                10_000_000
            } else {
                30_000_000
            }
        )
    }
}
#[test]
fn dual_observations_reject_stale_unknown_mismatched_or_reconnected_sources() {
    let generation = id::<RequestId>(1);
    let region = Region::Mainland;
    let observation = Observation {
        region: Some(region),
        at: DAY,
        generation,
    };
    let relay = Observation {
        at: DAY + 60,
        ..observation
    };
    assert_eq!(
        verified_until(region, generation, observation, relay, DAY + 60),
        Some(2 * DAY)
    );
    for changed in [
        Observation {
            region: None,
            ..relay
        },
        Observation {
            region: Some(Region::Overseas),
            ..relay
        },
        Observation {
            generation: id(2),
            ..relay
        },
        Observation {
            at: DAY + 61,
            ..relay
        },
    ] {
        assert_eq!(
            verified_until(region, generation, observation, changed, DAY + 60),
            None
        );
        assert_eq!(
            verified_until(region, generation, changed, observation, DAY + 60),
            None
        );
    }
    assert_eq!(
        verified_until(region, generation, observation, relay, 2 * DAY),
        None
    );
    assert_eq!(
        verified_until(Region::Overseas, generation, observation, relay, DAY + 60),
        None
    );
}
