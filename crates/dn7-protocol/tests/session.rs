//! Server and relay transition tests with no network or clock.

mod support;

use std::sync::{
    Barrier, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use dn7_protocol::types::SequenceNumber;
use dn7_protocol::v1::session::{
    RelaySession, RelayState, ServerSession, SessionState, SessionState::*, SessionTimeout,
    StateError,
};

fn server_at(stage: SessionState) -> Result<ServerSession, StateError> {
    let mut server = ServerSession::default();
    if stage != Issued {
        server.redeem()?;
    }
    if matches!(stage, Connecting | Ready | Closing) {
        server.progress(SequenceNumber::new(1), Connecting)?;
    }
    if matches!(stage, Ready | Closing) {
        server.progress(SequenceNumber::new(2), Ready)?;
    }
    if stage == Closing {
        server.progress(SequenceNumber::new(3), Closing)?;
    }
    assert_eq!(server.state(), stage);
    Ok(server)
}

#[test]
fn states_are_exact_strings() -> serde_json::Result<()> {
    for (state, name) in [
        (Issued, "issued"),
        (Attaching, "attaching"),
        (Connecting, "connecting"),
        (Ready, "ready"),
        (Closing, "closing"),
        (Closed, "closed"),
        (Failed, "failed"),
    ] {
        let raw = format!(r#""{name}""#);
        assert_eq!(serde_json::to_string(&state)?, raw);
        assert_eq!(serde_json::from_str::<SessionState>(&raw)?, state);
    }
    for raw in [r#""Ready""#, r#"{"ready":null}"#, "0", "null"] {
        assert!(serde_json::from_str::<SessionState>(raw).is_err());
    }
    Ok(())
}

#[test]
fn concurrent_redemption_has_one_winner_even_if_the_reply_is_lost() {
    let server = Mutex::new(ServerSession::default());
    let start = Barrier::new(8);
    let accepted = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                start.wait();
                if server
                    .lock()
                    .is_ok_and(|mut session| session.redeem().is_ok())
                {
                    accepted.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    assert_eq!(accepted.load(Ordering::Relaxed), 1);
    assert!(server.into_inner().is_ok_and(|mut session| {
        session.state() == Attaching && session.redeem() == Err(StateError::GrantUnavailable)
    }));
}

#[test]
fn progress_cannot_skip_steps_reuse_a_sequence_or_go_backwards() -> Result<(), StateError> {
    let mut server = ServerSession::default();
    let seq = SequenceNumber::new;
    assert_eq!(server.state(), Issued);
    assert!(!server.can_renew());
    assert!(server.progress(seq(0), Connecting).is_err());
    server.redeem()?;
    assert!(server.can_renew());
    for target in [Issued, Attaching, Ready, Closing, Closed] {
        assert!(server.progress(seq(1), target).is_err());
    }
    server.progress(seq(1), Connecting)?;
    server.progress(seq(1), Connecting)?;
    assert_eq!(
        server.progress(seq(0), Ready),
        Err(StateError::InvalidSequence)
    );
    assert_eq!(
        server.progress(seq(1), Ready),
        Err(StateError::InvalidSequence)
    );
    server.progress(seq(2), Ready)?;
    assert!(server.progress(seq(3), Connecting).is_err());
    assert!(server.progress(seq(3), Closed).is_err());
    server.progress(seq(3), Closing)?;
    assert!(!server.can_renew());
    assert!(server.fail().is_err());
    server.progress(seq(4), Closed)?;
    server.progress(seq(4), Closed)?;
    server.close()?;
    server.cancel();
    assert!(server.redeem().is_err());
    assert!(server.progress(seq(5), Ready).is_err());
    assert!(server.fail().is_err());
    assert!(!server.can_renew());
    assert_eq!(server.state(), Closed);
    Ok(())
}

#[test]
fn cancellation_and_readiness_are_serialized_in_both_orders() -> Result<(), StateError> {
    for stage in [Issued, Attaching, Connecting, Ready] {
        let mut server = server_at(stage)?;
        server.cancel();
        server.cancel();
        assert!(server.redeem().is_err());
        assert!(!server.can_renew());
        assert!(server.progress(SequenceNumber::new(2), Ready).is_err());
        if stage == Ready {
            assert_eq!(server.state(), Closing);
            assert!(!server.was_cancelled());
            server.close()?;
            assert_eq!(server.state(), Closed);
        } else {
            assert_eq!(server.state(), Failed);
            assert!(server.was_cancelled());
            server.fail()?;
            assert!(server.close().is_err());
        }
        server.timeout(SessionTimeout::Lease);
        assert_eq!(server.timeout_reason(), None);
        assert!(server.take_cleanup());
        assert!(!server.take_cleanup());
    }
    Ok(())
}

#[test]
fn deadlines_only_end_their_own_phases_and_preserve_the_first_cause() -> Result<(), StateError> {
    use SessionTimeout::*;
    for (stage, deadline, outcome) in [
        (Issued, Ticket, Failed),
        (Attaching, Establishment, Failed),
        (Connecting, Establishment, Failed),
        (Attaching, Lease, Failed),
        (Connecting, Lease, Failed),
        (Ready, Lease, Failed),
        (Closing, Lease, Closed),
        (Closing, Cleanup, Closed),
    ] {
        let mut server = server_at(stage)?;
        assert!(!server.take_cleanup());
        server.timeout(deadline);
        assert_eq!(server.state(), outcome);
        assert!(!server.can_renew());
        assert!(server.take_cleanup());
        server.timeout(deadline);
        server.timeout(Cleanup);
        server.timeout(Lease);
        server.cancel();
        assert!(server.redeem().is_err());
        if stage != Issued {
            assert!(server.progress(SequenceNumber::new(4), Ready).is_err());
            server.progress(SequenceNumber::new(5), outcome)?;
        }
        assert_eq!(server.timeout_reason(), Some(deadline));
        assert_eq!(server.state(), outcome);
        assert!(!server.was_cancelled());
        assert!(!server.take_cleanup());
    }
    for (stage, stale) in [
        (Issued, Lease),
        (Attaching, Ticket),
        (Connecting, Cleanup),
        (Ready, Establishment),
        (Ready, Cleanup),
        (Closing, Establishment),
    ] {
        let mut server = server_at(stage)?;
        server.timeout(stale);
        assert_eq!(server.state(), stage);
        assert_eq!(server.timeout_reason(), None);
        assert!(!server.take_cleanup());
    }
    Ok(())
}

#[test]
fn fatal_failure_after_ready_is_terminal() -> Result<(), StateError> {
    let mut server = ServerSession::default();
    server.redeem()?;
    for (seq, state) in [(1, Connecting), (2, Ready), (3, Failed), (3, Failed)] {
        server.progress(SequenceNumber::new(seq), state)?;
    }
    server.cancel();
    assert!(!server.was_cancelled());
    assert!(!server.can_renew());
    assert!(server.progress(SequenceNumber::new(4), Closing).is_err());
    assert_eq!(server.state(), Failed);
    Ok(())
}

#[test]
fn stop_wins_over_late_callbacks_and_cleanup_can_be_claimed_only_once()
-> Result<(), Box<dyn std::error::Error>> {
    for stage in [
        RelayState::AwaitingAttach,
        RelayState::AwaitingGrant,
        RelayState::AwaitingConnectingAck,
        RelayState::Connecting,
        RelayState::OpeningPty,
        RelayState::AwaitingReady,
        RelayState::Forwarding,
    ] {
        let mut relay = support::relay_at(stage)?;
        assert_eq!(relay.state(), stage);
        assert!(!relay.take_cleanup());
        relay.stop();
        relay.revoke();
        assert!(relay.pty_ready().is_err());
        assert!(relay.ready_sent().is_err());
        assert_eq!(relay.state(), RelayState::CleanupPending);
        assert!(relay.take_cleanup());
        relay.stop();
        assert!(relay.attach().is_err());
        assert!(!relay.take_cleanup());
        assert_eq!(relay.state(), RelayState::CleanupTaken);
    }
    Ok(())
}

#[test]
fn relay_requires_one_attach_and_an_explicit_grant() -> Result<(), Box<dyn std::error::Error>> {
    use dn7_protocol::v1::control::{self, ServerMessage};
    let ServerMessage::Accepted(grant) = control::decode_server(include_bytes!(
        "../../../contracts/v1/fixtures/valid/downstream/accepted.json"
    ))?
    else {
        return Err("expected grant".into());
    };
    let id = "51e63b9c-31a3-49a2-94e0-fc13c5ff86a7".parse()?;
    let mut relay = RelaySession::default();
    assert!(relay.accepted(&grant.payload, id).is_err());
    relay.attach()?;
    assert!(relay.pty_ready().is_err());
    assert!(relay.ready_sent().is_err());
    assert!(relay.attach().is_err());
    assert!(relay.accepted(&grant.payload, id).is_err());
    assert!(relay.take_cleanup());
    Ok(())
}
