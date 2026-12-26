use super::*;

#[test]
fn never_retry_setup_permission_and_unknown_errors() {
    let now = Instant::now();
    let mut b = Backoff::default();
    for kind in [
        ErrorKind::InvalidInput,
        ErrorKind::PermissionDenied,
        ErrorKind::Unsupported,
        ErrorKind::AddrInUse,
        ErrorKind::Other,
        ErrorKind::TimedOut,
    ] {
        assert_eq!(b.failure(&kind.into(), now), None);
    }
    #[cfg(unix)]
    for code in [
        libc::EBADF,
        libc::ENOTSOCK,
        libc::EINVAL,
        libc::EFAULT,
        libc::EACCES,
        libc::EPERM,
    ] {
        assert_eq!(b.failure(&Error::from_raw_os_error(code), now), None);
    }
    assert!(!b.accepted(now));
}

#[test]
fn each_listener_has_an_independent_budget_and_notice_rate() {
    let at = Instant::now();
    let mut b = Backoff::default();
    let mut other = Backoff::default();
    let err = Error::from(ErrorKind::ConnectionReset);
    let expected = Some(Retry {
        until: at + Duration::from_millis(10),
        report: true,
    });
    assert_eq!(b.failure(&err, at), expected);
    assert_eq!(other.failure(&err, at), expected);
    assert!(b.accepted(at));
    assert!(!b.accepted(at));
    assert_eq!(
        b.failure(&err, at),
        Some(Retry {
            until: at + Duration::from_millis(10),
            report: false
        })
    );
    assert!(!b.accepted(at));
    assert_eq!(
        other.failure(&err, at),
        Some(Retry {
            until: at + Duration::from_millis(20),
            report: false
        })
    );
    assert!(b.failure(&err, at + NOTICE).is_some_and(|r| r.report));
    assert!(b.accepted(at + NOTICE));
    assert!(other.accepted(at + NOTICE));
}

#[test]
fn alternating_faults_stop_after_a_bounded_burst_or_monotonic_deadline() {
    let start = Instant::now();
    let mut b = Backoff::default();
    let mut now = start;
    let network = Error::from(ErrorKind::ConnectionAborted);
    let resource = Error::from(ErrorKind::OutOfMemory);
    for n in 0..=MAX_FAILURES {
        let error = if n % 2 == 0 { &network } else { &resource };
        let Some(r) = b.failure(error, now) else {
            break;
        };
        assert!(r.until > now && r.until <= now + Duration::from_secs(1));
        now = r.until;
    }
    assert_eq!(now, start + LIMIT);
    assert_eq!(b.failure(&network, now), None);
    assert!(b.accepted(now));
    assert_eq!(
        b.failure(&resource, now).map(|r| r.until),
        Some(now + Duration::from_millis(100))
    );
    assert_eq!(b.failure(&network, start), None);
    let mut frozen = Backoff::default();
    for _ in 0..MAX_FAILURES {
        assert!(frozen.failure(&network, start).is_some());
    }
    assert_eq!(frozen.failure(&network, start), None);
}

#[cfg(unix)]
#[test]
fn resource_pressure_retries_more_slowly_on_tcp_and_local_listeners() {
    let now = Instant::now();
    for code in [libc::EMFILE, libc::ENFILE, libc::ENOBUFS, libc::ENOMEM] {
        for mut b in [Backoff::default(), Backoff::local()] {
            let err = Error::from_raw_os_error(code);
            for ms in [100, 200, 400, 800, 1000, 1000] {
                assert_eq!(
                    b.failure(&err, now).map(|r| r.until),
                    Some(now + Duration::from_millis(ms))
                );
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn pending_network_errors_only_apply_to_bound_tcp() {
    let now = Instant::now();
    for code in [
        libc::ENETDOWN,
        libc::EPROTO,
        libc::ENOPROTOOPT,
        libc::EHOSTDOWN,
        libc::ENONET,
        libc::EHOSTUNREACH,
        libc::EOPNOTSUPP,
        libc::ENETUNREACH,
    ] {
        let err = Error::from_raw_os_error(code);
        assert!(Backoff::default().failure(&err, now).is_some());
        assert_eq!(Backoff::local().failure(&err, now), None);
    }
}
