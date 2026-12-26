//! Time bounds for authenticated connections, credentials and leases.
//! Supply both clock readings from the same observation, sampling the
//! monotonic clock first. Keep the original window across later checks.

use std::{
    num::NonZeroU32,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Failure to establish a live, representable lifetime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InvalidTime {
    /// Inactive at the supplied wall-clock observation, including exact expiry.
    #[error("inactive validity window")]
    Inactive,
    /// A clock cannot represent the requested deadline.
    #[error("unrepresentable validity window")]
    Overflow,
}

/// Convert a nonnegative Unix second to a representable clock value.
/// Whether to accept a pre-epoch start date is a caller policy.
pub fn unix_seconds(seconds: u64) -> Result<SystemTime, InvalidTime> {
    UNIX_EPOCH
        .checked_add(Duration::from_secs(seconds))
        .ok_or(InvalidTime::Overflow)
}

/// Both the UTC range and a non-extensible monotonic deadline must hold.
/// An empty intersection is a valid value that is never live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    start: SystemTime,
    end: SystemTime,
    deadline: Instant,
}

impl Window {
    /// Anchor once, rejecting future, empty or expired intervals.
    pub fn at(
        start: SystemTime,
        end: SystemTime,
        mono: Instant,
        wall: SystemTime,
    ) -> Result<Self, InvalidTime> {
        if wall < start || wall >= end {
            return Err(InvalidTime::Inactive);
        }
        let left = end
            .duration_since(wall)
            .map_err(|_| InvalidTime::Inactive)?;
        let deadline = mono.checked_add(left).ok_or(InvalidTime::Overflow)?;
        Ok(Self {
            start,
            end,
            deadline,
        })
    }
    /// Inclusive wall-clock start.
    pub fn start(self) -> SystemTime {
        self.start
    }
    /// Exclusive wall-clock end.
    pub fn end(self) -> SystemTime {
        self.end
    }
    /// Exclusive monotonic end, even if the wall clock has moved backwards.
    pub fn deadline(self) -> Instant {
        self.deadline
    }
    /// Narrow the wall interval independently of a previously set timer.
    #[must_use]
    pub fn restrict(self, start: SystemTime, end: SystemTime) -> Self {
        Self {
            start: self.start.max(start),
            end: self.end.min(end),
            ..self
        }
    }
    /// Impose a stricter timer without extending either clock.
    #[must_use]
    pub fn cap(self, deadline: Instant) -> Self {
        Self {
            deadline: self.deadline.min(deadline),
            ..self
        }
    }
    /// Preserve all three constraints of both input windows.
    #[must_use]
    pub fn intersect(self, other: Self) -> Self {
        self.restrict(other.start, other.end).cap(other.deadline)
    }
    /// Test both observations. An equality at either end stops work.
    pub fn contains(self, mono: Instant, wall: SystemTime) -> bool {
        self.start <= wall && wall < self.end && mono < self.deadline
    }
    /// Remaining time, taking the more restrictive clock.
    pub fn remaining(self, mono: Instant, wall: SystemTime) -> Option<Duration> {
        if !self.contains(mono, wall) {
            return None;
        }
        Some(
            self.end
                .duration_since(wall)
                .ok()?
                .min(self.deadline.checked_duration_since(mono)?),
        )
    }
    /// Bound a V1 TTL by whole milliseconds. Fractions never round up.
    pub fn ttl(self, mono: Instant, wall: SystemTime, cap: NonZeroU32) -> Option<NonZeroU32> {
        let ms = self
            .remaining(mono, wall)?
            .as_millis()
            .min(u128::from(cap.get()));
        NonZeroU32::new(ms as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_and_rollback_are_exclusive_and_never_extend_a_grant() -> Result<(), InvalidTime> {
        let mono = Instant::now();
        let wall = unix_seconds(1_700_000_000)?;
        let second = Duration::from_secs(1);
        let end = wall + 5 * second;
        let window = Window::at(wall, end, mono, wall + second)?;
        assert_eq!(window.deadline(), mono + 4 * second);
        assert!(window.contains(mono, wall));
        assert!(!window.contains(mono, end));
        assert!(!window.contains(mono, wall - second));
        assert!(!window.contains(mono + 4 * second, wall));
        assert_eq!(window.remaining(mono + 3 * second, wall), Some(second));
        assert_eq!(window.remaining(mono, end - second), Some(second));
        assert_eq!(
            Window::at(wall, end, mono, wall - second),
            Err(InvalidTime::Inactive)
        );
        assert_eq!(Window::at(wall, end, mono, end), Err(InvalidTime::Inactive));
        assert_eq!(
            Window::at(end, wall, mono, wall),
            Err(InvalidTime::Inactive)
        );
        assert_eq!(unix_seconds(u64::MAX), Err(InvalidTime::Overflow));
        Ok(())
    }

    #[test]
    fn intersection_uses_the_latest_start_and_both_earliest_ends() -> Result<(), InvalidTime> {
        let mono = Instant::now();
        let wall = UNIX_EPOCH;
        let ms = Duration::from_millis(1);
        let first = Window::at(wall, wall + 10 * ms, mono, wall)?.cap(mono + 3 * ms);
        let second = Window::at(wall + ms, wall + 8 * ms, mono, wall + ms)?;
        let scope = first.intersect(second);
        assert_eq!(scope, second.intersect(first));
        assert_eq!(scope.start(), wall + ms);
        assert_eq!(scope.end(), wall + 8 * ms);
        assert_eq!(scope.cap(mono + 20 * ms).deadline(), mono + 3 * ms);
        assert!(
            scope
                .ttl(
                    mono + 2 * ms + Duration::from_nanos(1),
                    wall + ms,
                    NonZeroU32::MAX
                )
                .is_none()
        );
        assert_eq!(
            scope.ttl(mono, wall + ms, NonZeroU32::MIN),
            Some(NonZeroU32::MIN)
        );
        assert_eq!(
            scope.ttl(mono, wall + ms, NonZeroU32::MAX),
            NonZeroU32::new(3)
        );
        let empty = scope.restrict(wall + 8 * ms, wall + 9 * ms);
        assert!(!empty.contains(mono, wall + 8 * ms));
        Ok(())
    }
}
