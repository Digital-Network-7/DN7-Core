//! In-memory transcript with distinct clients, Relay and Server. The test PTY
//! reads only an encoded control response, never the HTTP request object.

mod support;

use std::{error::Error, num::NonZeroU32, time::Duration};

use dn7_protocol::v1::{
    CodecError, Correlated, OUTPUT_WINDOW_BYTES,
    control::{self, RelayMessage as Up, ServerMessage as Down},
    exchange::{ExchangeError, Issuance, PendingGrant},
    http,
    lease::{LeaseError, RelayLease},
    session::{RelaySession, RelayState, SessionState, SessionTimeout, StateError},
    terminal::{self, ClientMessage, Ready, RelayMessage},
};
use dn7_types::{RelayId, SequenceNumber, TerminalSize};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;
macro_rules! sample {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../contracts/v1/fixtures/valid/",
            $name,
            ".json"
        ))
    };
}

const NODE: &str = "79cf8a56-fc36-4583-9b19-09296e9ac863";

fn issue() -> Result<Issuance> {
    let request = http::decode_request(sample!("request/create"))?;
    let issued = http::decode_issued(sample!("issued/issued"))?;
    Ok(Issuance::new(request, issued.session_id, NODE.parse()?))
}

fn redeem() -> Result<Correlated<control::Redeem>> {
    let Up::Redeem(r) = control::decode_relay(sample!("upstream/redeem"))? else {
        return Err("expected redemption".into());
    };
    Ok(r)
}

fn accepted() -> Result<Correlated<control::Accepted>> {
    let Down::Accepted(r) = control::decode_server(sample!("downstream/accepted"))? else {
        return Err("expected grant".into());
    };
    Ok(*r)
}

fn pending() -> Result<(PendingGrant, Correlated<control::Redeem>)> {
    let ClientMessage::Attach(attach) = terminal::decode_client(sample!("client/attach"))? else {
        return Err("expected attach".into());
    };
    Ok(PendingGrant::begin(attach, redeem()?.request_id)?)
}

fn progress(server: &mut Issuance, request: &[u8], response: &[u8]) -> Result<Down> {
    let Up::Progress(report) = control::decode_relay(request)? else {
        return Err("expected progress".into());
    };
    server.report(NODE.parse()?, &report.payload)?;
    let Down::Progressed(reply) = control::decode_server(response)? else {
        return Err("expected confirmation".into());
    };
    assert_eq!(report, reply);
    Ok(Down::Progressed(reply))
}

// Only the mock Server sees the HTTP request. The accepted fixture supplies
// the saved configuration, lease and budget for this authorized target.
fn server_grant(create: &[u8], redemption: &[u8]) -> Result<(Issuance, Vec<u8>)> {
    let create = http::decode_request(create)?;
    let issued = http::decode_issued(sample!("issued/issued"))?;
    let Up::Redeem(request) = control::decode_relay(redemption)? else {
        return Err("expected redeem".into());
    };
    let grant = control::Accepted {
        session_id: issued.session_id,
        device_id: create.device_id,
        identity_id: create.identity_id,
        purpose: create.purpose,
        terminal: create.terminal,
        ..accepted()?.payload
    };
    let mut server = Issuance::new(create, issued.session_id, NODE.parse()?);
    server.redeem(
        &request.payload,
        SequenceNumber::new(1),
        NODE.parse()?,
        grant.session_lease_id,
    )?;
    let wire = control::encode_server(&Down::Accepted(Box::new(Correlated {
        request_id: request.request_id,
        payload: grant,
    })))?;
    Ok((server, wire))
}

fn relay_open_pty(
    relay: &mut RelaySession,
    pending: PendingGrant,
    wire: &[u8],
    mut report: impl FnMut(&[u8], &[u8]) -> Result<Down>,
) -> Result<(TerminalSize, Vec<u8>, RelayLease)> {
    let Down::Accepted(response) = control::decode_server(wire)? else {
        return Err("expected grant".into());
    };
    let client_id = pending.accept(&response)?;
    let grant = response.payload;
    let mut lease = RelayLease::new(
        grant.session_id,
        grant.session_lease_id,
        grant.lease_ttl_ms,
        Duration::ZERO,
        Duration::from_millis(70),
    )?;
    let Up::Progress(expected) = control::decode_relay(sample!("upstream/progress-connecting"))?
    else {
        return Err("expected connecting report".into());
    };
    let connecting = relay.accepted(&grant, expected.request_id)?;
    assert_eq!(connecting, expected);
    let ack = report(
        &control::encode_relay(&Up::Progress(connecting))?,
        sample!("downstream/progressed-connecting"),
    )?;
    relay.confirm_connecting(&ack, &mut lease, Duration::from_millis(100))?;
    relay.begin_pty(&mut lease, Duration::from_millis(500))?;
    let pty = grant.terminal;
    relay.pty_ready()?;
    relay.buffer_output(3)?;
    assert!(relay.send_output(3).is_err());
    report(
        sample!("upstream/progress"),
        sample!("downstream/progressed"),
    )?;
    lease.check(Duration::from_secs(1))?;
    let ready = RelayMessage::Ready(Correlated {
        request_id: client_id,
        payload: Ready {
            session_id: grant.session_id,
            terminal: pty,
            output_window_bytes: NonZeroU32::try_from(OUTPUT_WINDOW_BYTES)?,
        },
    });
    let reply = terminal::encode_relay(&ready)?;
    relay.ready_sent()?;
    Ok((pty, reply, lease))
}

#[test]
fn relay_opens_the_requested_pty_only_once_and_closes_cleanly() -> Result {
    let create = sample!("request/create");
    let mut request = http::decode_request(create)?;
    assert_eq!(request.terminal, TerminalSize::try_new(137, 43)?);
    assert_eq!(accepted()?.payload.terminal, request.terminal);
    let ready = run_session(create, request.terminal)?;
    assert_eq!(
        RelayMessage::Ready(ready),
        terminal::decode_relay(sample!("relay/ready"))?
    );
    request.terminal = TerminalSize::try_new(91, 27)?;
    run_session(&http::encode_request(&request)?, request.terminal)?;
    Ok(())
}

fn run_session(create: &[u8], requested: TerminalSize) -> Result<Correlated<Ready>> {
    let mut relay = RelaySession::default();
    relay.attach()?;
    let (pending, exchange) = pending()?;
    let redemption = control::encode_relay(&Up::Redeem(exchange))?;
    let (mut server, grant) = server_grant(create, &redemption)?;
    let (pty, reply, mut lease) = relay_open_pty(&mut relay, pending, &grant, |up, down| {
        progress(&mut server, up, down)
    })?;
    assert_eq!(server.session().state(), SessionState::Ready);
    assert_eq!(relay.pty_ready(), Err(StateError::InvalidTransition));
    assert_eq!(pty, requested);
    let RelayMessage::Ready(ready) = terminal::decode_relay(&reply)? else {
        return Err("expected ready".into());
    };
    let ClientMessage::Attach(attach) = terminal::decode_client(sample!("client/attach"))? else {
        return Err("expected attach".into());
    };
    assert_eq!(ready.request_id, attach.request_id);
    assert_eq!(ready.payload.session_id, attach.payload.session_id);
    assert_eq!(ready.payload.terminal, requested);
    assert_eq!(ready.payload.output_window_bytes.get(), OUTPUT_WINDOW_BYTES);
    relay.send_output(3)?;
    relay.commit_output(3)?;
    let ClientMessage::Ack(ack) = terminal::decode_client(sample!("client/ack"))? else {
        return Err("expected ack".into());
    };
    relay.acknowledge(ack.consumed_bytes)?;
    assert_eq!(relay.output_available(), OUTPUT_WINDOW_BYTES as usize);

    let Up::Renew(renew) = control::decode_relay(sample!("upstream/renew"))? else {
        return Err("expected renewal".into());
    };
    assert_eq!(
        lease.begin_renewal(renew.request_id, Duration::from_secs(20))?,
        renew.payload
    );
    let Down::Renewed(ok) = control::decode_server(sample!("downstream/renewed"))? else {
        return Err("expected renewal response".into());
    };
    lease.accept_renewal(ok.request_id, &ok.payload, Duration::from_secs(21))?;
    lease.check(Duration::from_secs(65))?;
    relay.stop();
    progress(
        &mut server,
        sample!("upstream/progress-closing"),
        sample!("downstream/progressed-closing"),
    )?;
    assert!(relay.take_cleanup());
    progress(
        &mut server,
        sample!("upstream/progress-closed"),
        sample!("downstream/progressed-closed"),
    )?;
    assert_eq!(server.session().state(), SessionState::Closed);
    assert!(!server.session().can_renew());
    assert!(server.take_cleanup());
    assert!(!server.take_cleanup());
    assert!(!relay.take_cleanup());
    assert_eq!(
        lease.check(Duration::from_secs(80)),
        Err(LeaseError::Expired)
    );
    Ok(ready)
}

#[test]
fn a_missing_size_is_rejected_and_a_substituted_size_is_visible_in_the_echo() -> Result {
    let create = sample!("request/create");
    let (mut server, wire) = server_grant(create, sample!("upstream/redeem"))?;
    let mut grant: serde_json::Value = serde_json::from_slice(&wire)?;
    let payload = grant["payload"].as_object_mut().ok_or("expected payload")?;
    assert!(payload.remove("terminal").is_some());
    assert_eq!(
        control::decode_server(&serde_json::to_vec(&grant)?),
        Err(CodecError::InvalidMessage)
    );

    // A valid but altered grant is all the Relay can see. The client can
    // detect the substitution by comparing the echo with its own request.
    let altered = TerminalSize::try_new(91, 43)?;
    grant["payload"]["terminal"] = serde_json::to_value(altered)?;
    let wire = serde_json::to_vec(&grant)?;
    let mut relay = RelaySession::default();
    relay.attach()?;
    let (pty, reply, _) = relay_open_pty(&mut relay, pending()?.0, &wire, |up, down| {
        progress(&mut server, up, down)
    })?;
    assert_eq!(pty, altered);
    let RelayMessage::Ready(ready) = terminal::decode_relay(&reply)? else {
        return Err("expected ready".into());
    };
    assert_eq!(ready.payload.terminal, altered);
    assert_ne!(
        ready.payload.terminal,
        http::decode_request(create)?.terminal
    );
    Ok(())
}

#[test]
fn cleanup_timeout_and_closed_report_can_race_without_repeating_cleanup() -> Result {
    let Up::Progress(closed) = control::decode_relay(sample!("upstream/progress-closed"))? else {
        return Err("expected closed report".into());
    };
    let node = NODE.parse()?;
    for timeout_first in [true, false] {
        let (mut server, _) = server_grant(sample!("request/create"), sample!("upstream/redeem"))?;
        progress(
            &mut server,
            sample!("upstream/progress-connecting"),
            sample!("downstream/progressed-connecting"),
        )?;
        progress(
            &mut server,
            sample!("upstream/progress"),
            sample!("downstream/progressed"),
        )?;
        server.cancel();
        server.cancel();
        assert_eq!(server.session().state(), SessionState::Closing);
        assert!(!server.take_cleanup());
        if timeout_first {
            server.timeout(SessionTimeout::Cleanup);
        } else {
            server.report(node, &closed.payload)?;
        }
        assert_eq!(server.session().state(), SessionState::Closed);
        assert!(server.take_cleanup());
        server.timeout(SessionTimeout::Cleanup);
        server.timeout(SessionTimeout::Cleanup);
        server.report(node, &closed.payload)?;
        server.report(node, &closed.payload)?;
        let late = control::Progress {
            state: SessionState::Ready,
            seq: SequenceNumber::new(5),
            ..closed.payload
        };
        assert_eq!(
            server.report(node, &late),
            Err(ExchangeError::State(StateError::InvalidTransition))
        );
        assert_eq!(server.session().state(), SessionState::Closed);
        assert_eq!(
            server.session().timeout_reason(),
            timeout_first.then_some(SessionTimeout::Cleanup)
        );
        assert!(!server.session().can_renew());
        assert!(!server.take_cleanup());
    }
    Ok(())
}

#[test]
fn lost_http_response_replaces_only_the_unconsumed_generation() -> Result {
    let mut record = issue()?;
    let request = http::decode_request(sample!("request/create"))?;
    let (id, state, first) = record.status(&request)?;
    assert_eq!(state, SessionState::Issued);
    let next = record.replace_ticket(&request, first)?;
    assert_eq!(record.status(&request)?.0, id);
    assert!(record.replace_ticket(&request, first).is_err());
    let mut conflict = http::decode_request(sample!("request/create"))?;
    conflict.device_id = "17e79ac3-7a32-4b6e-b5e3-d4c8cf324c7c".parse()?;
    assert_eq!(record.status(&conflict), Err(ExchangeError::Conflict));
    let lease = accepted()?.payload.session_lease_id;
    let relay: RelayId = NODE.parse()?;
    let stale = redeem()?.payload;
    assert!(record.redeem(&stale, first, relay, lease).is_err());
    let replacement = control::Redeem {
        session_id: id,
        ticket: "EXAMPLE_REPLACEMENT".parse()?,
    };
    assert!(
        record
            .redeem(
                &replacement,
                next,
                "dd8ed334-4fde-421e-98f7-a597013b38de".parse()?,
                lease
            )
            .is_err()
    );
    record.redeem(&replacement, next, relay, lease)?;
    assert!(record.redeem(&stale, first, relay, lease).is_err());
    Ok(())
}

#[test]
fn lost_redemption_response_cannot_create_a_second_session() -> Result {
    let mut record = issue()?;
    let request = http::decode_request(sample!("request/create"))?;
    let (_, _, generation) = record.status(&request)?;
    let lease = accepted()?.payload.session_lease_id;
    let redemption = redeem()?.payload;
    let node = NODE.parse()?;
    record.redeem(&redemption, generation, node, lease)?;
    assert_eq!(record.status(&request)?.1, SessionState::Attaching);
    assert!(record.redeem(&redemption, generation, node, lease).is_err());
    assert!(record.replace_ticket(&request, generation).is_err());
    record.cancel();
    assert!(!record.session().can_renew());
    assert!(record.redeem(&redemption, generation, node, lease).is_err());
    assert!(record.replace_ticket(&request, generation).is_err());
    Ok(())
}

#[test]
fn mismatched_grants_never_confirm_the_attach() -> Result {
    let mut reply = accepted()?;
    reply.request_id = "17e79ac3-7a32-4b6e-b5e3-d4c8cf324c7c".parse()?;
    assert_eq!(pending()?.0.accept(&reply), Err(ExchangeError::Unmatched));
    let mut reply = accepted()?;
    reply.payload.session_id = "17e79ac3-7a32-4b6e-b5e3-d4c8cf324c7c".parse()?;
    assert_eq!(pending()?.0.accept(&reply), Err(ExchangeError::Unmatched));
    Ok(())
}

#[test]
fn only_attach_can_start_a_connection_and_only_ready_can_resize() -> Result {
    let attach = terminal::decode_client(sample!("client/attach"))?;
    let close = terminal::decode_client(sample!("client/close"))?;
    let resize = terminal::decode_client(sample!("client/resize"))?;
    let ack = terminal::decode_client(sample!("client/ack"))?;
    for message in [&resize, &close, &ack] {
        let mut relay = RelaySession::default();
        assert!(relay.on_client(message).is_err());
        assert!(relay.take_cleanup());
    }
    let mut relay = RelaySession::default();
    relay.on_client(&attach)?;
    assert!(relay.on_client(&resize).is_err());
    assert!(relay.take_cleanup());
    let mut relay = support::relay_at(RelayState::Forwarding)?;
    relay.on_client(&resize)?;
    relay.send_output(3)?;
    relay.commit_output(3)?;
    relay.on_client(&ack)?;
    relay.on_client(&close)?;
    relay.on_client(&close)?;
    assert!(relay.take_cleanup());
    assert!(!relay.take_cleanup());
    Ok(())
}
