//! Lost HTTP and control replies for one authenticated operation. The Server
//! looks up this Issuance by account, login context and idempotency key.

use std::{error::Error, time::Duration};

use dn7_protocol::v1::{
    Correlated, MAX_BINARY_BYTES, OUTPUT_WINDOW_BYTES,
    control::{self, RelayMessage as Up, ServerMessage as Down},
    exchange::{ExchangeError, Issuance, PendingGrant},
    flow::FlowError,
    http,
    lease::{LeaseError, RelayLease},
    session::{RelaySession, RelayState, SessionState, StateError},
    terminal::{self, Attach, ClientMessage},
};
use dn7_types::{RelayId, SequenceNumber};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;
const NODE: &str = "79cf8a56-fc36-4583-9b19-09296e9ac863";
const REPLACEMENT: &str = "EXAMPLE_REPLACEMENT";

macro_rules! sample {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../contracts/v1/fixtures/valid/",
            $name,
            ".json"
        ))
    };
}

fn attach(
    issued: &[u8],
    client_id: &str,
    control_id: &str,
) -> TestResult<(RelaySession, PendingGrant, Vec<u8>)> {
    let issued = http::decode_issued(issued)?;
    let bytes = terminal::encode_client(&ClientMessage::Attach(Correlated {
        request_id: client_id.parse()?,
        payload: Attach {
            session_id: issued.session_id,
            ticket: issued.ticket,
        },
    }))?;
    let mut relay = RelaySession::default();
    let message = terminal::decode_client(&bytes)?;
    relay.on_client(&message)?;
    let ClientMessage::Attach(attach) = message else {
        return Err("expected attach".into());
    };
    let (pending, redeem) = PendingGrant::begin(attach, control_id.parse()?)?;
    Ok((relay, pending, control::encode_relay(&Up::Redeem(redeem))?))
}

fn redemption(bytes: &[u8]) -> TestResult<Correlated<control::Redeem>> {
    let Up::Redeem(request) = control::decode_relay(bytes)? else {
        return Err("expected redemption".into());
    };
    Ok(request)
}

struct DelayedGrant {
    server: Issuance,
    relay: RelaySession,
    pending: PendingGrant,
    reply: Vec<u8>,
}

fn lose_both_replies() -> TestResult<DelayedGrant> {
    let node: RelayId = NODE.parse()?;
    let create = sample!("request/create");
    let mut issued = http::decode_issued(sample!("issued/issued"))?;
    let mut server = Issuance::new(http::decode_request(create)?, issued.session_id, node);
    let lost_http = http::encode_issued(&issued)?;

    // The client retries with the same operation key before learning the session ID.
    let retry = http::decode_request(create)?;
    let (session, state, first) = server.status(&retry)?;
    assert_eq!((session, state), (issued.session_id, SessionState::Issued));
    let mut changed = http::decode_request(create)?;
    changed.device_id = "17e79ac3-7a32-4b6e-b5e3-d4c8cf324c7c".parse()?;
    let changed = http::decode_request(&http::encode_request(&changed)?)?;
    assert_eq!(
        server.replace_ticket(&changed, first),
        Err(ExchangeError::Conflict)
    );

    let next = server.replace_ticket(&retry, first)?;
    let original = std::mem::replace(&mut issued.ticket, REPLACEMENT.parse()?);
    let (relay, pending, current) = attach(
        &http::encode_issued(&issued)?,
        "b44ac0fc-85b9-4c86-ab99-012f2700d6bb",
        "94bd0ec6-8bde-4bee-b3e6-88298c2c8e94",
    )?;
    // Deliver the old HTTP bytes on a competing connection before either redemption.
    let (mut stale, stale_pending, old) = attach(
        &lost_http,
        "876b195b-905c-4041-81f7-dc2b55ae9079",
        "8f915090-c622-4952-891e-4a638fb671ad",
    )?;
    let Down::Accepted(mut grant) = control::decode_server(sample!("downstream/accepted"))? else {
        return Err("expected grant".into());
    };
    let lease_id = grant.payload.session_lease_id;
    let mut grants = 0;
    let mut redeem = |request: Correlated<control::Redeem>| {
        // This lookup stands in for verified ticket records on the Server.
        let ticket = request.payload.ticket.expose_secret();
        let generation = if ticket == original.expose_secret() {
            first
        } else {
            assert!(ticket == REPLACEMENT, "unknown test ticket");
            next
        };
        server.redeem(&request.payload, generation, node, lease_id)?;
        grants += 1;
        Ok::<_, ExchangeError>(request.request_id)
    };
    assert_eq!(redeem(redemption(&old)?), Err(ExchangeError::Unavailable));
    grant.request_id = redeem(redemption(&current)?)?;
    let reply = control::encode_server(&Down::Accepted(grant))?;
    assert_eq!(
        redeem(redemption(&current)?),
        Err(ExchangeError::Unavailable)
    );
    assert_eq!(grants, 1);
    assert_eq!(
        server.status(&retry)?,
        (session, SessionState::Attaching, next)
    );
    assert_eq!(
        server.replace_ticket(&retry, next),
        Err(ExchangeError::Unavailable)
    );

    // A matching session ID cannot authorize a different control request.
    let Down::Accepted(response) = control::decode_server(&reply)? else {
        return Err("expected grant".into());
    };
    assert_eq!(
        stale_pending.accept(&response),
        Err(ExchangeError::Unmatched)
    );
    stale.stop();
    assert!(stale.take_cleanup());
    assert!(!stale.take_cleanup());
    assert_eq!(relay.state(), RelayState::AwaitingGrant);
    Ok(DelayedGrant {
        server,
        relay,
        pending,
        reply,
    })
}

fn progress(server: &mut Issuance, bytes: &[u8]) -> TestResult<Down> {
    let Up::Progress(report) = control::decode_relay(bytes)? else {
        return Err("expected progress report".into());
    };
    server.report(NODE.parse()?, &report.payload)?;
    let (id, payload) = (report.request_id, report.payload);
    let ack = control::encode_server(&Down::Progressed(report))?;
    let Down::Progressed(reply) = control::decode_server(&ack)? else {
        return Err("expected confirmation".into());
    };
    assert_eq!((reply.request_id, reply.payload), (id, payload));
    Ok(Down::Progressed(reply))
}

// Count simulated I/O at the point the caller starts it, never at completion.
#[derive(Default)]
struct Target {
    connections: usize,
    ptys: usize,
}

impl Target {
    fn connect(
        &mut self,
        relay: &mut RelaySession,
        reply: &Down,
        lease: &mut RelayLease,
        now: Duration,
    ) -> Result<(), StateError> {
        relay.confirm_connecting(reply, lease, now)?;
        self.connections += 1;
        Ok(())
    }

    fn open_pty(
        &mut self,
        relay: &mut RelaySession,
        lease: &mut RelayLease,
        now: Duration,
    ) -> Result<(), StateError> {
        relay.begin_pty(lease, now)?;
        self.ptys += 1;
        Ok(())
    }
}

fn first_report() -> TestResult<Correlated<control::Progress>> {
    let Up::Progress(report) = control::decode_relay(sample!("upstream/progress-connecting"))?
    else {
        return Err("expected connecting report".into());
    };
    Ok(report)
}

fn live_lease(grant: &control::Accepted) -> TestResult<RelayLease> {
    Ok(RelayLease::new(
        grant.session_id,
        grant.session_lease_id,
        grant.lease_ttl_ms,
        Duration::ZERO,
        Duration::from_secs(1),
    )?)
}

#[test]
fn cancellation_before_the_delayed_grant_prevents_any_pty() -> TestResult {
    let DelayedGrant {
        mut server,
        mut relay,
        pending,
        reply,
    } = lose_both_replies()?;
    server.cancel();
    relay.on_client(&terminal::decode_client(sample!("client/close"))?)?;
    assert_eq!(server.session().state(), SessionState::Failed);
    assert!(server.session().was_cancelled());
    assert!(server.take_cleanup());
    assert!(relay.take_cleanup());

    let Down::Accepted(grant) = control::decode_server(&reply)? else {
        return Err("expected delayed grant".into());
    };
    pending.accept(&grant)?;
    let late = first_report()?;
    assert_eq!(
        relay.accepted(&grant.payload, late.request_id),
        Err(StateError::InvalidTransition)
    );
    assert_eq!(
        server.report(NODE.parse()?, &late.payload),
        Err(ExchangeError::State(StateError::InvalidTransition))
    );
    let mut target = Target::default();
    let mut lease = live_lease(&grant.payload)?;
    assert!(
        target
            .open_pty(&mut relay, &mut lease, Duration::from_secs(1))
            .is_err()
    );
    assert_eq!(target.ptys, 0);
    assert_eq!(relay.pty_ready(), Err(StateError::InvalidTransition));
    assert_eq!(relay.ready_sent(), Err(StateError::InvalidTransition));
    server.cancel();
    relay.revoke();
    assert!(!server.session().can_renew());
    assert!(!server.take_cleanup());
    assert!(!relay.take_cleanup());
    Ok(())
}

#[test]
fn server_cancels_before_delayed_grant_without_a_local_close() -> TestResult {
    let DelayedGrant {
        mut server,
        mut relay,
        pending,
        reply,
    } = lose_both_replies()?;
    // Only the Server has seen the cancellation. Neither the client close
    // nor an unsolicited revocation has reached the Relay.
    server.cancel();
    let Down::Accepted(grant) = control::decode_server(&reply)? else {
        return Err("expected delayed grant".into());
    };
    pending.accept(&grant)?;
    let mut lease = live_lease(&grant.payload)?;
    let mut target = Target::default();
    let now = Duration::from_secs(2);
    let report = relay.accepted(&grant.payload, first_report()?.request_id)?;
    assert_eq!(relay.state(), RelayState::AwaitingConnectingAck);
    assert!(target.open_pty(&mut relay, &mut lease, now).is_err());
    assert!(relay.pty_ready().is_err());
    let wire = control::encode_relay(&Up::Progress(report))?;
    let Up::Progress(late) = control::decode_relay(&wire)? else {
        return Err("expected connecting report".into());
    };
    assert_eq!(
        server.report(NODE.parse()?, &late.payload),
        Err(ExchangeError::State(StateError::InvalidTransition))
    );
    let Down::Error(mut error) = control::decode_server(sample!("downstream/error"))? else {
        return Err("expected denial".into());
    };
    error.request_id = Some(late.request_id);
    let denial = control::decode_server(&control::encode_server(&Down::Error(error))?)?;
    assert_eq!(
        target.connect(&mut relay, &denial, &mut lease, now),
        Err(StateError::Unconfirmed)
    );
    assert_eq!(relay.state(), RelayState::CleanupPending);
    // Even an exact echo arriving after rejection must not revive setup.
    assert!(
        target
            .connect(&mut relay, &Down::Progressed(late), &mut lease, now)
            .is_err()
    );
    assert!(target.open_pty(&mut relay, &mut lease, now).is_err());
    assert_eq!((target.connections, target.ptys), (0, 0));
    assert!(server.take_cleanup());
    assert!(relay.take_cleanup());
    relay.revoke();
    server.cancel();
    assert!(!server.take_cleanup());
    assert!(!relay.take_cleanup());
    Ok(())
}

#[test]
fn only_the_exact_connecting_echo_on_a_live_lease_allows_target_io() -> TestResult {
    let Down::Accepted(grant) = control::decode_server(sample!("downstream/accepted"))? else {
        return Err("expected grant".into());
    };
    let report = first_report()?;
    let mut target = Target::default();
    let other = "17e79ac3-7a32-4b6e-b5e3-d4c8cf324c7c";
    for field in [
        "request",
        "session",
        "lease",
        "seq",
        "state",
        "expiry",
        "revoked",
        "other_lease",
        "stopped",
    ] {
        let mut relay = RelaySession::default();
        relay.attach()?;
        let mut ack = relay.accepted(&grant.payload, report.request_id)?;
        let mut lease = live_lease(&grant.payload)?;
        let mut now = Duration::from_secs(1);
        let expected = match field {
            "expiry" => {
                now = Duration::from_millis(grant.payload.lease_ttl_ms.get().into());
                StateError::Lease(LeaseError::Expired)
            }
            "revoked" => {
                let Down::Revoked(event) = control::decode_server(sample!("downstream/revoked"))?
                else {
                    return Err("expected revocation".into());
                };
                lease.revoke(&event)?;
                StateError::Lease(LeaseError::Revoked)
            }
            "other_lease" => {
                lease = RelayLease::new(
                    grant.payload.session_id,
                    other.parse()?,
                    grant.payload.lease_ttl_ms,
                    Duration::ZERO,
                    now,
                )?;
                StateError::Lease(LeaseError::WrongLease)
            }
            "stopped" => {
                relay.stop();
                StateError::InvalidTransition
            }
            _ => {
                match field {
                    "request" => ack.request_id = other.parse()?,
                    "session" => ack.payload.session_id = other.parse()?,
                    "lease" => ack.payload.session_lease_id = other.parse()?,
                    "seq" => ack.payload.seq = SequenceNumber::new(2),
                    "state" => ack.payload.state = SessionState::Ready,
                    _ => unreachable!(),
                }
                StateError::Unconfirmed
            }
        };
        assert_eq!(
            target.connect(&mut relay, &Down::Progressed(ack), &mut lease, now),
            Err(expected),
            "{field}"
        );
        assert!(target.open_pty(&mut relay, &mut lease, now).is_err());
        assert!(relay.take_cleanup());
        assert!(!relay.take_cleanup());
    }
    assert_eq!((target.connections, target.ptys), (0, 0));
    Ok(())
}

#[test]
fn authorization_is_rechecked_between_connection_and_pty_creation() -> TestResult {
    let Down::Accepted(grant) = control::decode_server(sample!("downstream/accepted"))? else {
        return Err("expected grant".into());
    };
    let mut target = Target::default();
    for revoke in [false, true] {
        let mut relay = RelaySession::default();
        relay.attach()?;
        let report = relay.accepted(&grant.payload, first_report()?.request_id)?;
        let mut lease = live_lease(&grant.payload)?;
        target.connect(
            &mut relay,
            &Down::Progressed(report),
            &mut lease,
            Duration::from_secs(1),
        )?;
        assert!(relay.pty_ready().is_err());
        let (now, reason) = if revoke {
            let Down::Revoked(event) = control::decode_server(sample!("downstream/revoked"))?
            else {
                return Err("expected revocation".into());
            };
            lease.revoke(&event)?;
            (Duration::from_secs(2), LeaseError::Revoked)
        } else {
            (
                Duration::from_millis(grant.payload.lease_ttl_ms.get().into()),
                LeaseError::Expired,
            )
        };
        assert_eq!(
            target.open_pty(&mut relay, &mut lease, now),
            Err(StateError::Lease(reason))
        );
        assert!(relay.take_cleanup());
        assert!(!relay.take_cleanup());
    }
    assert_eq!((target.connections, target.ptys), (2, 0));
    Ok(())
}

#[test]
fn delayed_grant_before_revocation_opens_one_pty_and_stops_at_full_credit() -> TestResult {
    let DelayedGrant {
        mut server,
        mut relay,
        pending,
        reply,
    } = lose_both_replies()?;
    let mut target = Target::default();
    let Down::Accepted(grant) = control::decode_server(&reply)? else {
        return Err("expected delayed grant".into());
    };
    let client_id = pending.accept(&grant)?;
    let mut lease = live_lease(&grant.payload)?;
    let now = Duration::from_secs(1);
    assert!(target.open_pty(&mut relay, &mut lease, now).is_err());
    let report = relay.accepted(&grant.payload, first_report()?.request_id)?;
    let wire = control::encode_relay(&Up::Progress(report))?;
    let ack = progress(&mut server, &wire)?;
    target.connect(&mut relay, &ack, &mut lease, now)?;
    assert!(target.connect(&mut relay, &ack, &mut lease, now).is_err());
    target.open_pty(&mut relay, &mut lease, now)?;
    assert!(target.open_pty(&mut relay, &mut lease, now).is_err());
    relay.pty_ready()?;
    progress(&mut server, sample!("upstream/progress"))?;
    assert_eq!(server.session().state(), SessionState::Ready);
    let terminal::RelayMessage::Ready(ready) = terminal::decode_relay(sample!("relay/ready"))?
    else {
        return Err("expected session.ready".into());
    };
    assert_eq!(ready.request_id, client_id);
    assert_eq!(ready.payload.session_id, grant.payload.session_id);
    relay.ready_sent()?;
    for _ in 0..OUTPUT_WINDOW_BYTES as usize / MAX_BINARY_BYTES {
        relay.send_output(MAX_BINARY_BYTES)?;
    }
    assert_eq!(relay.send_output(1), Err(FlowError::WindowFull));

    server.cancel();
    assert_eq!(server.session().state(), SessionState::Closing);
    let Down::Revoked(event) = control::decode_server(sample!("downstream/revoked"))? else {
        return Err("expected revocation".into());
    };
    lease.revoke(&event)?;
    relay.revoke();
    assert_eq!(
        lease.check(Duration::from_secs(2)),
        Err(LeaseError::Revoked)
    );
    assert_eq!(relay.pending_output(), 0);
    assert_eq!(relay.commit_output(1), Err(FlowError::InvalidState));
    assert!(relay.take_cleanup());
    progress(&mut server, sample!("upstream/progress-closed"))?;
    assert_eq!(server.session().state(), SessionState::Closed);
    assert!(server.take_cleanup());

    relay.revoke();
    assert_eq!(
        relay.accepted(&grant.payload, report.request_id),
        Err(StateError::InvalidTransition)
    );
    assert!(target.open_pty(&mut relay, &mut lease, now).is_err());
    assert_eq!((target.connections, target.ptys), (1, 1));
    progress(&mut server, sample!("upstream/progress-closed"))?;
    assert!(!server.session().can_renew());
    assert!(!server.take_cleanup());
    assert!(!relay.take_cleanup());
    Ok(())
}
