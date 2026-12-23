use super::{Grant, Operation, Phase, Report, Status, codec::check_grant};
use dn7_types::{ByteCount, SequenceNumber};
use thiserror::Error;

/// A failure cannot advance or overwrite previously recorded state.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub enum TransitionError {
    /// Invalid initial grant or wrong task, lease or generation.
    #[error("invalid transfer authority")]
    Authority,
    /// Out of order, conflicting or overflowing sequence.
    #[error("invalid report sequence")]
    Sequence,
    /// A cumulative counter regressed, exceeded the bound or violated size rules.
    #[error("invalid file progress")]
    Progress,
    /// A transition would skip authorization or misstate a stopped task.
    #[error("invalid transfer transition")]
    State,
}
/// A reason for ending the local stream without a definitive remote result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Interruption {
    /// Cancellation, logout or explicit revocation.
    Cancel,
    /// Deadline, process loss or broken transport.
    Lost,
}
/// Distinguishes safe report replay from one new state change.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// Persist the new state before acknowledging the report.
    Applied,
    /// The last report was already persisted with exactly this content.
    Duplicate,
}

/// The authority's lifecycle for one redeemed file operation. Persist each
/// update before acknowledgment. In particular, publishing is forbidden
/// until the matching Committing acknowledgment is received.
#[derive(Clone, Debug)]
pub struct Machine {
    grant: Grant,
    status: Status,
    last: Option<Report>,
}
impl Machine {
    /// Start after atomic redemption and validation of the local policy.
    pub fn new(grant: Grant) -> Result<Self, TransitionError> {
        check_grant(&grant).map_err(|_| TransitionError::Authority)?;
        let status = Status {
            transfer_id: grant.transfer_id,
            operation: grant.operation,
            phase: Phase::Pending,
            confirmed_bytes: ByteCount::new(0),
            sequence: SequenceNumber::new(0),
            cleanup_pending: false,
        };
        Ok(Self {
            grant,
            status,
            last: None,
        })
    }

    /// Current public view, with no credentials or remote addresses.
    pub fn status(&self) -> Status {
        self.status
    }

    /// Recover after losing a process or connection. A prior grant can never
    /// resume. An in-progress commit stays uncertain until independent proof.
    pub fn restore(grant: Grant, status: Status) -> Result<Self, TransitionError> {
        let mut machine = Self::new(grant)?;
        if status.transfer_id != machine.grant.transfer_id
            || status.operation != machine.grant.operation
        {
            return Err(TransitionError::Authority);
        }
        super::encode(&status).map_err(|_| TransitionError::State)?;
        machine.check_size(status.phase, status.confirmed_bytes)?;
        machine.status = status;
        machine.interrupt(Interruption::Lost);
        Ok(machine)
    }

    fn check_size(&self, phase: Phase, n: ByteCount) -> Result<(), TransitionError> {
        if n < self.status.confirmed_bytes
            || n > self.grant.max_bytes
            || (self.grant.operation == Operation::Upload
                && matches!(
                    phase,
                    Phase::Committing | Phase::Uncertain | Phase::Succeeded
                )
                && n != self.grant.max_bytes)
        {
            return Err(TransitionError::Progress);
        }
        Ok(())
    }

    /// Process one authenticated report from the same live transport. The
    /// caller validates the control generation and expiry before invoking it.
    pub fn record(&mut self, r: Report) -> Result<Outcome, TransitionError> {
        if r.transfer_id != self.grant.transfer_id || r.lease_id != self.grant.lease_id {
            return Err(TransitionError::Authority);
        }
        if self.last == Some(r) {
            return Ok(Outcome::Duplicate);
        }
        if self.status.sequence.get().checked_add(1) != Some(r.sequence.get()) {
            return Err(TransitionError::Sequence);
        }
        if self.status.phase.stopped() {
            return Err(TransitionError::State);
        }
        self.check_size(r.phase, r.confirmed_bytes)?;
        let upload = self.grant.operation == Operation::Upload;
        let valid = match self.status.phase {
            Phase::Pending => {
                matches!(r.phase, Phase::Streaming | Phase::Failed | Phase::Cancelled)
                    && r.confirmed_bytes.get() == 0
                    && !r.cleanup_pending
            }
            Phase::Streaming => match r.phase {
                Phase::Streaming | Phase::Failed | Phase::Cancelled => true,
                Phase::Committing => upload,
                Phase::Succeeded => !upload,
                _ => false,
            },
            Phase::Committing => {
                matches!(r.phase, Phase::Succeeded | Phase::Failed | Phase::Uncertain)
            }
            _ => false,
        };
        if !valid || (r.cleanup_pending && !upload) {
            return Err(TransitionError::State);
        }
        self.status.phase = r.phase;
        self.status.sequence = r.sequence;
        self.status.confirmed_bytes = r.confirmed_bytes;
        self.status.cleanup_pending = r.cleanup_pending;
        self.last = Some(r);
        Ok(Outcome::Applied)
    }

    /// Cancel local work. Once publication may have started, suppress retries
    /// and retain uncertainty until independent evidence is available.
    pub fn interrupt(&mut self, reason: Interruption) -> Status {
        if !self.status.phase.stopped() {
            if self.grant.operation == Operation::Upload && self.status.phase != Phase::Pending {
                self.status.cleanup_pending = true;
            }
            self.status.phase = if self.status.phase == Phase::Committing {
                Phase::Uncertain
            } else {
                match reason {
                    Interruption::Cancel => Phase::Cancelled,
                    Interruption::Lost => Phase::Failed,
                }
            };
            // An old positive commit acknowledgment must never be regenerated
            // for a task that the authority has since interrupted.
            self.last = None;
        }
        self.status
    }
}
