//! Terminal byte accounting for [RelaySession]. The transport owns the bytes
//! and timers. A full output window pauses only PTY reads.

use dn7_types::ByteCount;
use thiserror::Error;

use super::session::{RelaySession, RelayState};
use super::{INPUT_QUEUE_BYTES, MAX_BINARY_BYTES, OUTPUT_WINDOW_BYTES};

/// Rejected terminal operation.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum FlowError {
    /// The connection is not in the required phase.
    #[error("terminal operation out of order")]
    InvalidState,
    /// A single binary message exceeded the protocol limit.
    #[error("terminal message too large")]
    MessageTooLarge,
    /// Split the output or wait for credit while processing control messages.
    #[error("insufficient output credit")]
    WindowFull,
    /// Acknowledgment moved backwards or passed the last byte sent.
    #[error("invalid cumulative acknowledgment")]
    InvalidAck,
    /// The cumulative output position would overflow.
    #[error("output counter exhausted")]
    CounterOverflow,
    /// The relay cannot accept all input and must end the session.
    #[error("input queue exhausted")]
    InputFull,
    /// Local write completion exceeds the queued input or reserved output.
    #[error("write exceeds queued bytes")]
    InvalidWrite,
    /// The consumer failed to advance before its deadline.
    #[error("terminal consumption timed out")]
    SlowConsumer,
}

#[derive(Debug)]
pub(super) struct Flow {
    // Cumulative positions satisfy consumed <= committed <= reserved_end.
    reserved_end: ByteCount,
    committed: ByteCount,
    consumed: ByteCount,
    buffered_output: usize,
    pending_input: usize,
}

impl Default for Flow {
    fn default() -> Self {
        Self {
            reserved_end: ByteCount::new(0),
            committed: ByteCount::new(0),
            consumed: ByteCount::new(0),
            buffered_output: 0,
            pending_input: 0,
        }
    }
}

impl Flow {
    pub(super) fn discard_queued(&mut self) {
        self.reserved_end = self.committed;
        self.pending_input = 0;
        self.buffered_output = 0;
    }
}

impl RelaySession {
    fn terminate(&mut self, error: FlowError) -> Result<(), FlowError> {
        self.stop();
        Err(error)
    }

    /// Reserve space for early PTY output. Drain it in order after readiness.
    pub fn buffer_output(&mut self, len: usize) -> Result<(), FlowError> {
        if !matches!(
            self.state(),
            RelayState::Connecting | RelayState::AwaitingReady
        ) {
            return Err(FlowError::InvalidState);
        }
        if len > OUTPUT_WINDOW_BYTES as usize - self.flow.buffered_output {
            return Err(FlowError::WindowFull);
        }
        self.flow.buffered_output += len;
        Ok(())
    }

    /// Early PTY bytes that still need a transport write reservation.
    pub fn buffered_output(&self) -> usize {
        self.flow.buffered_output
    }

    /// Bytes reserved for transport writes that have yet to complete.
    pub fn pending_output(&self) -> usize {
        (self.flow.reserved_end.get() - self.flow.committed.get()) as usize
    }

    /// Remaining send credit, including any buffered PTY bytes to drain first.
    pub fn output_available(&self) -> usize {
        if self.state() != RelayState::Forwarding {
            return 0;
        }
        let outstanding = self.flow.reserved_end.get() - self.flow.consumed.get();
        OUTPUT_WINDOW_BYTES as usize - outstanding as usize
    }

    /// Reserve credit for one outgoing message, starting with buffered bytes.
    /// Call [Self::commit_output] on write completion or [Self::stop] on failure.
    pub fn send_output(&mut self, len: usize) -> Result<(), FlowError> {
        if self.state() != RelayState::Forwarding {
            return Err(FlowError::InvalidState);
        }
        if len > MAX_BINARY_BYTES {
            return Err(FlowError::MessageTooLarge);
        }
        if len > self.output_available() {
            return Err(FlowError::WindowFull);
        }
        let Some(end) = self.flow.reserved_end.get().checked_add(len as u64) else {
            return self.terminate(FlowError::CounterOverflow);
        };
        self.flow.reserved_end = ByteCount::new(end);
        self.flow.buffered_output = self.flow.buffered_output.saturating_sub(len);
        Ok(())
    }

    /// Commit successfully written PTY bytes once, in reservation order.
    /// Only committed bytes can be acknowledged. The write itself frees no credit.
    pub fn commit_output(&mut self, len: usize) -> Result<(), FlowError> {
        if self.state() != RelayState::Forwarding {
            return Err(FlowError::InvalidState);
        }
        if len > self.pending_output() {
            return Err(FlowError::InvalidWrite);
        }
        // The new position is bounded by the overflow-checked reservation end.
        self.flow.committed = ByteCount::new(self.flow.committed.get() + len as u64);
        Ok(())
    }

    /// Last valid cumulative output acknowledgment. Only advances reset the slow timer.
    pub fn consumed(&self) -> ByteCount {
        self.flow.consumed
    }

    /// Validate the cumulative position before using it in any subtraction.
    pub fn acknowledge(&mut self, consumed: ByteCount) -> Result<(), FlowError> {
        if self.state() != RelayState::Forwarding {
            return self.terminate(FlowError::InvalidState);
        }
        if consumed < self.flow.consumed || consumed > self.flow.committed {
            return self.terminate(FlowError::InvalidAck);
        }
        self.flow.consumed = consumed;
        Ok(())
    }

    /// Apply the current no-progress timeout, including a stalled transport write.
    pub fn slow_timeout(&mut self) -> Result<(), FlowError> {
        if self.state() != RelayState::Forwarding {
            return Err(FlowError::InvalidState);
        }
        if self.flow.consumed < self.flow.reserved_end {
            return self.terminate(FlowError::SlowConsumer);
        }
        Ok(())
    }

    /// Pending input still awaiting successful writes to the target.
    pub fn pending_input(&self) -> usize {
        self.flow.pending_input
    }

    /// Accept a complete client message or terminate without a partial enqueue.
    pub fn receive_input(&mut self, len: usize) -> Result<(), FlowError> {
        if self.state() != RelayState::Forwarding {
            return self.terminate(FlowError::InvalidState);
        }
        if len > MAX_BINARY_BYTES {
            return self.terminate(FlowError::MessageTooLarge);
        }
        if len > INPUT_QUEUE_BYTES - self.flow.pending_input {
            return self.terminate(FlowError::InputFull);
        }
        self.flow.pending_input += len;
        Ok(())
    }

    /// Release input capacity after a successful, possibly partial PTY write.
    pub fn input_written(&mut self, len: usize) -> Result<(), FlowError> {
        if self.state() != RelayState::Forwarding {
            return Err(FlowError::InvalidState);
        }
        self.flow.pending_input = self
            .flow
            .pending_input
            .checked_sub(len)
            .ok_or(FlowError::InvalidWrite)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reserve_last_byte() -> Result<RelaySession, Box<dyn std::error::Error>> {
        let mut relay = RelaySession::default();
        relay.attach()?;
        relay.accepted()?;
        relay.pty_ready()?;
        relay.ready_sent()?;
        relay.flow.reserved_end = ByteCount::new(u64::MAX - 1);
        relay.flow.committed = relay.flow.reserved_end;
        relay.flow.consumed = relay.flow.committed;
        relay.send_output(1)?;
        Ok(relay)
    }

    #[test]
    fn output_counter_never_wraps() -> Result<(), Box<dyn std::error::Error>> {
        let mut relay = reserve_last_byte()?;
        assert_eq!(relay.commit_output(2), Err(FlowError::InvalidWrite));
        relay.commit_output(1)?;
        relay.acknowledge(ByteCount::new(u64::MAX))?;
        assert_eq!(relay.send_output(1), Err(FlowError::CounterOverflow));
        assert_eq!(relay.flow.committed, ByteCount::new(u64::MAX));
        assert!(relay.take_cleanup());
        Ok(())
    }

    #[test]
    fn pending_writes_count_towards_counter_exhaustion() -> Result<(), Box<dyn std::error::Error>> {
        let mut relay = reserve_last_byte()?;
        assert_eq!(relay.send_output(1), Err(FlowError::CounterOverflow));
        assert_eq!(relay.flow.committed, ByteCount::new(u64::MAX - 1));
        assert_eq!(relay.pending_output(), 0);
        assert!(relay.take_cleanup());
        Ok(())
    }
}
