//! Set up the requested live phase for isolated flow and shutdown checks.

use std::{error::Error, time::Duration};

use dn7_protocol::v1::{
    control::{self, ServerMessage},
    lease::RelayLease,
    session::{RelaySession, RelayState},
    terminal,
};

pub fn relay_at(phase: RelayState) -> Result<RelaySession, Box<dyn Error>> {
    let mut relay = RelaySession::default();
    if phase == RelayState::AwaitingAttach {
        return Ok(relay);
    }
    let attach = terminal::decode_client(include_bytes!(
        "../../../../contracts/v1/fixtures/valid/client/attach.json"
    ))?;
    relay.on_client(&attach)?;
    if phase == RelayState::AwaitingGrant {
        return Ok(relay);
    }
    let ServerMessage::Accepted(grant) = control::decode_server(include_bytes!(
        "../../../../contracts/v1/fixtures/valid/downstream/accepted.json"
    ))?
    else {
        return Err("expected grant".into());
    };
    let reply = control::decode_server(include_bytes!(
        "../../../../contracts/v1/fixtures/valid/downstream/progressed-connecting.json"
    ))?;
    let ServerMessage::Progressed(ack) = &reply else {
        return Err("expected confirmation".into());
    };
    let grant = grant.payload;
    let mut lease = RelayLease::new(
        grant.session_id,
        grant.session_lease_id,
        grant.lease_ttl_ms,
        Duration::ZERO,
        Duration::ZERO,
    )?;
    relay.accepted(&grant, ack.request_id)?;
    if phase == RelayState::AwaitingConnectingAck {
        return Ok(relay);
    }
    relay.confirm_connecting(&reply, &mut lease, Duration::ZERO)?;
    if phase == RelayState::Connecting {
        return Ok(relay);
    }
    relay.begin_pty(&mut lease, Duration::ZERO)?;
    if phase == RelayState::OpeningPty {
        return Ok(relay);
    }
    relay.pty_ready()?;
    if phase == RelayState::Forwarding {
        relay.ready_sent()?;
    }
    assert_eq!(relay.state(), phase);
    Ok(relay)
}
