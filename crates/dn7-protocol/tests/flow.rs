//! Per-session flow control tests for the relay.

mod support;

use std::error::Error;

use dn7_protocol::types::ByteCount;
use dn7_protocol::v1::{
    INPUT_QUEUE_BYTES, MAX_BINARY_BYTES, OUTPUT_WINDOW_BYTES, Reason,
    flow::FlowError,
    session::{RelaySession, RelayState},
    terminal::{ClientMessage, Close},
};

const WINDOW: usize = OUTPUT_WINDOW_BYTES as usize;

fn forwarding() -> Result<RelaySession, Box<dyn Error>> {
    support::relay_at(RelayState::Forwarding)
}

fn reserve_window(relay: &mut RelaySession) -> Result<(), FlowError> {
    for _ in 0..WINDOW / MAX_BINARY_BYTES {
        relay.send_output(MAX_BINARY_BYTES)?;
    }
    assert_eq!(relay.output_available(), 0);
    assert_eq!(relay.pending_output(), WINDOW);
    assert_eq!(relay.send_output(1), Err(FlowError::WindowFull));
    Ok(())
}

#[test]
fn binary_messages_are_blocked_at_every_phase_before_ready() -> Result<(), Box<dyn Error>> {
    for stage in [
        RelayState::AwaitingAttach,
        RelayState::AwaitingGrant,
        RelayState::AwaitingConnectingAck,
        RelayState::Connecting,
        RelayState::OpeningPty,
        RelayState::AwaitingReady,
    ] {
        let mut relay = support::relay_at(stage)?;
        assert_eq!(relay.state(), stage);
        assert_eq!(relay.output_available(), 0);
        assert_eq!(relay.send_output(1), Err(FlowError::InvalidState));
        assert_eq!(relay.commit_output(1), Err(FlowError::InvalidState));
        assert_eq!(relay.receive_input(1), Err(FlowError::InvalidState));
        assert!(relay.take_cleanup());
    }
    Ok(())
}

#[test]
fn early_output_is_bounded_and_does_not_count_as_already_sent() -> Result<(), Box<dyn Error>> {
    for stage in [
        RelayState::AwaitingAttach,
        RelayState::AwaitingConnectingAck,
        RelayState::Connecting,
    ] {
        assert!(support::relay_at(stage)?.buffer_output(1).is_err());
    }
    let mut relay = support::relay_at(RelayState::OpeningPty)?;
    relay.buffer_output(WINDOW - 1)?;
    relay.pty_ready()?;
    relay.buffer_output(1)?;
    assert_eq!(relay.buffer_output(usize::MAX), Err(FlowError::WindowFull));
    assert_eq!(relay.buffered_output(), WINDOW);
    relay.ready_sent()?;
    relay.send_output(MAX_BINARY_BYTES)?;
    assert_eq!(relay.buffered_output(), WINDOW - MAX_BINARY_BYTES);
    assert_eq!(relay.pending_output(), MAX_BINARY_BYTES);
    assert_eq!(relay.output_available(), WINDOW - MAX_BINARY_BYTES);
    relay.commit_output(MAX_BINARY_BYTES)?;
    assert_eq!(relay.pending_output(), 0);
    assert_eq!(relay.output_available(), WINDOW - MAX_BINARY_BYTES);
    assert_eq!(
        relay.acknowledge(ByteCount::new(WINDOW as u64)),
        Err(FlowError::InvalidAck)
    );
    assert_eq!(relay.buffered_output(), 0);
    assert!(relay.take_cleanup());
    Ok(())
}

#[test]
fn ack_cannot_release_credit_for_a_blocked_write() -> Result<(), Box<dyn Error>> {
    let mut relay = forwarding()?;
    relay.send_output(MAX_BINARY_BYTES)?;
    assert_eq!(
        relay.acknowledge(ByteCount::new(MAX_BINARY_BYTES as u64)),
        Err(FlowError::InvalidAck)
    );
    assert_eq!(relay.consumed(), ByteCount::new(0));
    assert_eq!(relay.output_available(), 0);
    assert_eq!(relay.pending_output(), 0);
    assert_eq!(
        relay.send_output(MAX_BINARY_BYTES),
        Err(FlowError::InvalidState)
    );
    assert_eq!(
        relay.commit_output(MAX_BINARY_BYTES),
        Err(FlowError::InvalidState)
    );
    assert!(relay.take_cleanup());
    assert!(!relay.take_cleanup());
    Ok(())
}

#[test]
fn only_the_committed_prefix_of_a_full_window_can_be_acked() -> Result<(), Box<dyn Error>> {
    let mut relay = forwarding()?;
    reserve_window(&mut relay)?;
    relay.commit_output(MAX_BINARY_BYTES)?;
    assert_eq!(relay.output_available(), 0);
    let committed = MAX_BINARY_BYTES as u64;
    relay.acknowledge(ByteCount::new(committed))?;
    assert_eq!(relay.output_available(), MAX_BINARY_BYTES);
    relay.send_output(MAX_BINARY_BYTES)?;
    assert_eq!(relay.pending_output(), WINDOW);
    assert_eq!(relay.send_output(1), Err(FlowError::WindowFull));
    assert_eq!(
        relay.acknowledge(ByteCount::new(committed + 1)),
        Err(FlowError::InvalidAck)
    );
    assert_eq!(relay.consumed(), ByteCount::new(committed));
    assert!(relay.take_cleanup());
    Ok(())
}

#[test]
fn invalid_local_completions_leave_reservations_unchanged() -> Result<(), Box<dyn Error>> {
    let mut relay = forwarding()?;
    assert_eq!(relay.commit_output(1), Err(FlowError::InvalidWrite));
    relay.send_output(3)?;
    relay.send_output(5)?;
    relay.commit_output(3)?;
    assert_eq!(
        relay.commit_output(usize::MAX),
        Err(FlowError::InvalidWrite)
    );
    assert_eq!(relay.commit_output(6), Err(FlowError::InvalidWrite));
    assert_eq!(relay.pending_output(), 5);
    assert_eq!(relay.output_available(), WINDOW - 8);
    relay.acknowledge(ByteCount::new(3))?;
    relay.commit_output(5)?;
    assert_eq!(relay.commit_output(5), Err(FlowError::InvalidWrite));
    relay.acknowledge(ByteCount::new(8))?;
    assert_eq!(relay.output_available(), WINDOW);
    Ok(())
}

#[test]
fn partial_credit_resumes_output_and_duplicate_acks_add_nothing() -> Result<(), Box<dyn Error>> {
    let mut relay = forwarding()?;
    assert_eq!(
        relay.send_output(MAX_BINARY_BYTES + 1),
        Err(FlowError::MessageTooLarge)
    );
    reserve_window(&mut relay)?;
    relay.commit_output(WINDOW)?;
    relay.acknowledge(ByteCount::new(7))?;
    relay.acknowledge(ByteCount::new(7))?;
    assert_eq!(relay.output_available(), 7);
    assert_eq!(relay.send_output(8), Err(FlowError::WindowFull));
    relay.send_output(7)?;
    assert_eq!(relay.output_available(), 0);
    relay.commit_output(7)?;
    relay.acknowledge(ByteCount::new(WINDOW as u64 + 7))?;
    assert_eq!(relay.output_available(), WINDOW);
    relay.slow_timeout()?;
    assert_eq!(relay.state(), RelayState::Forwarding);
    Ok(())
}

#[test]
fn impossible_acks_terminate_before_subtraction_or_position_change() -> Result<(), Box<dyn Error>> {
    for invalid in [3, 9, u64::MAX] {
        let mut relay = forwarding()?;
        relay.send_output(8)?;
        relay.commit_output(8)?;
        relay.acknowledge(ByteCount::new(4))?;
        assert_eq!(
            relay.acknowledge(ByteCount::new(invalid)),
            Err(FlowError::InvalidAck)
        );
        assert_eq!(relay.consumed(), ByteCount::new(4));
        assert_eq!(relay.output_available(), 0);
        assert!(relay.take_cleanup());
    }
    Ok(())
}

#[test]
fn close_and_revoke_discard_blocked_writes_once() -> Result<(), Box<dyn Error>> {
    for revoke in [false, true] {
        let mut relay = forwarding()?;
        reserve_window(&mut relay)?;
        relay.receive_input(1)?;
        if revoke {
            relay.revoke();
        } else {
            relay.on_client(&ClientMessage::Close(Close {
                reason: Reason::User,
            }))?;
        }
        assert_eq!(relay.pending_input(), 0);
        assert_eq!(relay.pending_output(), 0);
        assert_eq!(relay.output_available(), 0);
        assert_eq!(relay.commit_output(1), Err(FlowError::InvalidState));
        assert_eq!(relay.send_output(1), Err(FlowError::InvalidState));
        assert!(relay.take_cleanup());
        assert_eq!(relay.commit_output(1), Err(FlowError::InvalidState));
        assert!(relay.acknowledge(ByteCount::new(1)).is_err());
        assert!(!relay.take_cleanup());
    }
    Ok(())
}

#[test]
fn stalled_writes_and_acks_time_out_per_connection() -> Result<(), Box<dyn Error>> {
    let mut blocked = forwarding()?;
    let mut slow = forwarding()?;
    let mut live = forwarding()?;
    reserve_window(&mut blocked)?;
    assert_eq!(blocked.slow_timeout(), Err(FlowError::SlowConsumer));
    assert_eq!(blocked.pending_output(), 0);
    assert!(blocked.take_cleanup());
    reserve_window(&mut slow)?;
    slow.commit_output(WINDOW)?;
    slow.acknowledge(ByteCount::new(0))?;
    assert_eq!(slow.slow_timeout(), Err(FlowError::SlowConsumer));
    assert!(slow.take_cleanup());
    live.send_output(1)?;
    live.commit_output(1)?;
    live.receive_input(1)?;
    Ok(())
}

#[test]
fn input_is_released_by_completed_writes_or_explicit_termination() -> Result<(), Box<dyn Error>> {
    let mut relay = forwarding()?;
    for _ in 0..INPUT_QUEUE_BYTES / MAX_BINARY_BYTES {
        relay.receive_input(MAX_BINARY_BYTES)?;
    }
    assert_eq!(relay.pending_input(), INPUT_QUEUE_BYTES);
    assert_eq!(
        relay.input_written(usize::MAX),
        Err(FlowError::InvalidWrite)
    );
    relay.input_written(5)?;
    assert_eq!(relay.pending_input(), INPUT_QUEUE_BYTES - 5);
    relay.receive_input(5)?;
    assert_eq!(relay.receive_input(1), Err(FlowError::InputFull));
    assert_eq!(relay.pending_input(), 0);
    assert!(relay.take_cleanup());

    let mut oversized = forwarding()?;
    assert_eq!(
        oversized.receive_input(usize::MAX),
        Err(FlowError::MessageTooLarge)
    );
    assert!(oversized.take_cleanup());
    Ok(())
}
