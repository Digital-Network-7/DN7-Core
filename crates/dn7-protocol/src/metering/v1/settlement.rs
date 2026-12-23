//! Compare cumulative evidence with the last committed task snapshot.
//! The authority supplies that snapshot inside its transaction.
use super::Report;
use thiserror::Error;

/// An invalid arithmetic or state transition cannot enter confirmed totals.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub enum SettlementError {
    /// Invalid totals, direction or first sequence.
    #[error("invalid metering evidence")]
    Invalid,
    /// Wrong task, allocation or authenticated control generation.
    #[error("metering scope mismatch")]
    Mismatch,
    /// Same sequence with different data, a rollback, or revived final state.
    #[error("conflicting metering evidence")]
    Conflict,
}
/// Newly confirmed logical bytes. The high-speed column is a subset.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Delta {
    /// Additional uplink bytes.
    pub up: u64,
    /// Additional downlink bytes.
    pub down: u64,
    /// Newly confirmed high-speed portion of the total.
    pub high: u64,
}
/// Outcome of comparison with one authenticated, durable high-water mark.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    /// Commit both this delta and the full replacement snapshot atomically.
    Apply(Delta),
    /// Same sequence and identical snapshot. No new usage.
    Duplicate,
    /// An older observation. Never echo an unverified old value as committed.
    Stale,
}

impl Report {
    // Called only after structural validation has checked every sum and
    // subset. Check the ordinary-speed portion independently too.
    fn evidence(self) -> [(u64, u64); 4] {
        let up = self.up.get();
        let down = self.down.get();
        let uu = self.unknown_up.get();
        let ud = self.unknown_down.get();
        let high = self.high.get();
        let uh = self.unknown_high.get();
        [
            (up, uu),
            (down, ud),
            (high, uh),
            (up + down - high, uu + ud - uh),
        ]
    }

    /// Compute the exact delta without updating any state. Caller separately
    /// verifies the committed task binding, allowance and remaining credit.
    pub fn change_from(&self, previous: Option<&Self>) -> Result<Change, SettlementError> {
        use SettlementError::*;
        self.validate().map_err(|_| Invalid)?;
        let mut delta = Delta {
            up: self.up.get(),
            down: self.down.get(),
            high: self.high.get(),
        };
        let Some(old) = previous else {
            if self.sequence.get() != 1 {
                return Err(Invalid);
            }
            return Ok(Change::Apply(delta));
        };
        old.validate().map_err(|_| Invalid)?;
        if old.task != self.task {
            return Err(Mismatch);
        }
        if self.sequence < old.sequence {
            return Ok(Change::Stale);
        }
        if self.sequence == old.sequence {
            return if self == old {
                Ok(Change::Duplicate)
            } else {
                Err(Conflict)
            };
        }
        if old.final_report && (!self.final_report || self.evidence() == old.evidence()) {
            return Err(Conflict);
        }
        for ((known, pending), (current, still_pending)) in
            old.evidence().into_iter().zip(self.evidence())
        {
            if current < known || old.final_report && current + still_pending > known + pending {
                return Err(Conflict);
            }
        }
        delta.up -= old.up.get();
        delta.down -= old.down.get();
        delta.high -= old.high.get();
        Ok(Change::Apply(delta))
    }
}
