//! Bounded retry after an error from an already bound listening socket.
//!
//! The owner supplies monotonic observations and handles sockets, waiting,
//! shutdown and logging. Never apply this policy to bind, authentication,
//! protocol errors or a deadline imposed by the owner.
use std::{
    io::{Error, ErrorKind},
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(30);
const NOTICE: Duration = Duration::from_secs(15);
const MAX_WAIT: u64 = 1_000;
const MAX_FAILURES: u8 = 40;

/// Retry only this listener. Its other operations must be able to run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Retry {
    /// Absolute monotonic deadline, retained across unrelated wakeups.
    pub until: Instant,
    /// The caller may log a fixed diagnostic without request or peer data.
    pub report: bool,
}

/// Keep one independent instance per listener. The default is a bound
/// TCP listener. Use [Self::local] for a Unix domain socket.
#[derive(Debug, Default)]
pub struct Backoff {
    local: bool,
    started: Option<Instant>,
    failures: u8,
    last_failure: Option<Instant>,
    reported: bool,
    last_notice: Option<Instant>,
}

impl Backoff {
    /// Local sockets cannot forward pending TCP/IP connection errors.
    pub fn local() -> Self {
        Self {
            local: true,
            ..Self::default()
        }
    }

    /// Return a retry deadline, or `None` to propagate the original error.
    /// All error classes consume the same continuous failure budget.
    pub fn failure(&mut self, error: &Error, now: Instant) -> Option<Retry> {
        let base = initial_delay(error, self.local)?;
        if self.failures >= MAX_FAILURES || self.last_failure.is_some_and(|at| at > now) {
            return None;
        }
        let start = *self.started.get_or_insert(now);
        let end = start.checked_add(LIMIT)?;
        if now >= end {
            return None;
        }
        let ms = (base << self.failures.min(7)).min(MAX_WAIT);
        let until = now.checked_add(Duration::from_millis(ms))?.min(end);
        self.last_failure = Some(now);
        self.failures += 1;
        let report = self
            .last_notice
            .is_none_or(|at| now.saturating_duration_since(at) >= NOTICE);
        if report {
            self.reported = true;
            self.last_notice = Some(now);
        }
        Some(Retry { until, report })
    }

    /// Reset the failure budget after a real accept. A recovery notice is
    /// paired with a prior diagnostic, even when the fault was very brief.
    /// Keep the last warning time to bound logs across flapping connections.
    pub fn accepted(&mut self, now: Instant) -> bool {
        if self.last_failure.is_some_and(|at| at > now) {
            return false;
        }
        self.started = None;
        self.failures = 0;
        self.last_failure = None;
        std::mem::take(&mut self.reported)
    }
}

fn initial_delay(error: &Error, local: bool) -> Option<u64> {
    #[cfg(unix)]
    if matches!(
        error.raw_os_error(),
        Some(libc::EMFILE | libc::ENFILE | libc::ENOBUFS | libc::ENOMEM)
    ) {
        return Some(100);
    }
    if !local && pending_network_error(error) {
        return Some(10);
    }
    match error.kind() {
        ErrorKind::ConnectionReset
        | ErrorKind::ConnectionAborted
        | ErrorKind::ConnectionRefused
        | ErrorKind::Interrupted
        | ErrorKind::WouldBlock => Some(10),
        ErrorKind::OutOfMemory => Some(100),
        _ => None,
    }
}

// Linux can report a pending network error on accept itself. An established
// TCP listener has already passed socket construction, bind and listen.
// https://man7.org/linux/man-pages/man2/accept.2.html
#[cfg(any(target_os = "linux", target_os = "android"))]
fn pending_network_error(error: &Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(
            libc::ENETDOWN
                | libc::EPROTO
                | libc::ENOPROTOOPT
                | libc::EHOSTDOWN
                | libc::ENONET
                | libc::EHOSTUNREACH
                | libc::EOPNOTSUPP
                | libc::ENETUNREACH
        )
    )
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn pending_network_error(_: &Error) -> bool {
    false
}

#[cfg(test)]
mod tests;
