//! Public API and raw JSON validation tests.

use dn7_protocol::{ErrorCode, ErrorPayload};

#[test]
fn known_error_codes_round_trip_as_exact_strings() -> serde_json::Result<()> {
    use ErrorCode::*;

    for (wire, code) in [
        ("protocol.unsupported_version", ProtocolUnsupportedVersion),
        ("protocol.unknown_type", ProtocolUnknownType),
        ("protocol.invalid_state", ProtocolInvalidState),
        ("auth.invalid_grant", AuthInvalidGrant),
        ("relay.unavailable", RelayUnavailable),
        ("agent.route_pending", AgentRoutePending),
        ("agent.route_changed", AgentRouteChanged),
        ("agent.offline", AgentOffline),
        ("ssh.host_key_unknown", SshHostKeyUnknown),
        ("ssh.host_key_changed", SshHostKeyChanged),
        ("ssh.authentication_failed", SshAuthenticationFailed),
        ("terminal.slow_consumer", TerminalSlowConsumer),
    ] {
        let raw = format!(r#""{wire}""#);
        assert_eq!(serde_json::from_slice::<ErrorCode>(raw.as_bytes())?, code);
        assert_eq!(serde_json::to_string(&code)?, raw);
    }
    Ok(())
}

#[test]
fn known_payload_preserves_both_flags_independently() -> serde_json::Result<()> {
    let changed = br#"{"code":"ssh.host_key_changed","fatal":true,"retryable":false}"#;
    let error: ErrorPayload = serde_json::from_slice(changed)?;
    assert_eq!(error.code(), ErrorCode::SshHostKeyChanged);
    assert!(error.fatal());
    assert!(!error.retryable());
    let encoded = serde_json::to_vec(&error)?;
    assert_eq!(serde_json::from_slice::<ErrorPayload>(&encoded)?, error);

    let busy = br#"{"retryable":true,"fatal":false,"code":"relay.unavailable"}"#;
    let error: ErrorPayload = serde_json::from_slice(busy)?;
    assert_eq!(
        error,
        ErrorPayload::new(ErrorCode::RelayUnavailable, false, true)
    );
    assert!(error.retryable());
    Ok(())
}

#[test]
fn unknown_codes_are_receive_only_and_never_authorize_retries() -> serde_json::Result<()> {
    for fatal in [true, false] {
        let raw = format!(r#"{{"code":"future.private_text","fatal":{fatal},"retryable":true}}"#);
        let error: ErrorPayload = serde_json::from_slice(raw.as_bytes())?;
        assert_eq!(error, ErrorPayload::new(ErrorCode::Unknown, fatal, true));
        assert_eq!(error.code(), ErrorCode::Unknown);
        assert_eq!(error.fatal(), fatal);
        assert!(!error.retryable());
        assert!(!format!("{error:?}").contains("private_text"));
        assert!(serde_json::to_vec(&error).is_err());
    }
    Ok(())
}

#[test]
fn only_strings_can_be_error_codes() {
    use serde::de::{
        Deserialize,
        value::{BytesDeserializer, Error},
    };

    let raw = BytesDeserializer::<Error>::new(b"relay.unavailable");
    assert!(ErrorCode::deserialize(raw).is_err());
    for raw in [
        "null",
        "42",
        "true",
        "[]",
        "{}",
        r#"{"relay.unavailable":null}"#,
    ] {
        assert!(
            serde_json::from_slice::<ErrorCode>(raw.as_bytes()).is_err(),
            "{raw}"
        );
    }
}

#[test]
fn payload_requires_exactly_three_typed_fields_even_for_unknown_codes() {
    for raw in [
        r#"["auth.invalid_grant",true,false]"#,
        r#"{"fatal":true,"retryable":false}"#,
        r#"{"code":"other","retryable":false}"#,
        r#"{"code":"other","fatal":true}"#,
        r#"{"code":null,"fatal":true,"retryable":false}"#,
        r#"{"code":"other","fatal":1,"retryable":false}"#,
        r#"{"code":"other","fatal":true,"retryable":"false"}"#,
        r#"{"code":"other","code":"other","fatal":true,"retryable":false}"#,
        r#"{"code":"other","fatal":true,"f\u0061tal":false,"retryable":false}"#,
        r#"{"code":"other","fatal":true,"retryable":false,"retryable":true}"#,
        r#"{"code":"other","fatal":true,"retryable":false,"message":"details"}"#,
    ] {
        assert!(
            serde_json::from_slice::<ErrorPayload>(raw.as_bytes()).is_err(),
            "{raw}"
        );
    }
}

#[test]
fn invalid_input_is_absent_from_diagnostics() {
    assert!(
        serde_json::from_slice::<ErrorCode>(b"123456")
            .is_err_and(|error| !error.to_string().contains("123456"))
    );
    for raw in [
        r#""private_text""#,
        r#"{"code":"auth.invalid_grant","fatal":"private_text","retryable":true}"#,
        r#"{"code":"auth.invalid_grant","fatal":true,"retryable":false,"private_text":1}"#,
    ] {
        assert!(
            serde_json::from_slice::<ErrorPayload>(raw.as_bytes())
                .is_err_and(|error| !error.to_string().contains("private_text"))
        );
    }
}
