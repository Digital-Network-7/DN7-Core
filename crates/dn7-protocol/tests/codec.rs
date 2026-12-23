//! Raw input and encoding limits for V1. All samples contain fictitious data.
use std::{error::Error, num::NonZeroU32};

use dn7_protocol::v1::{
    CodecError, MAX_BINARY_BYTES, MAX_JSON_BYTES, OUTPUT_WINDOW_BYTES, control, http, terminal,
};

type Result = std::result::Result<(), Box<dyn Error>>;

const ATTACH: &str = include_str!("../../../contracts/v1/fixtures/valid/client/attach.json");
const READY: &str = include_str!("../../../contracts/v1/fixtures/valid/relay/ready.json");
const GRANT: &str = include_str!("../../../contracts/v1/fixtures/valid/downstream/accepted.json");
const ISSUED: &str = include_str!("../../../contracts/v1/fixtures/valid/issued/issued.json");

#[test]
fn json_limits_are_inclusive_and_apply_in_both_directions() -> Result {
    let mut input = ATTACH.as_bytes().to_vec();
    input.resize(MAX_JSON_BYTES, b' ');
    let attach = terminal::decode_client(&input)?;
    assert!(terminal::encode_client(&attach)?.len() <= MAX_JSON_BYTES);
    input.push(b' ');
    assert!(matches!(
        terminal::decode_client(&input),
        Err(CodecError::TooLarge)
    ));
    let mut grant = control::decode_server(GRANT.as_bytes())?;
    let control::ServerMessage::Accepted(msg) = &mut grant else {
        return Err("expected accepted grant".into());
    };
    msg.payload.budget_ref = "x".repeat(MAX_JSON_BYTES);
    assert_eq!(control::encode_server(&grant), Err(CodecError::TooLarge));
    Ok(())
}

#[test]
fn a_maximum_ticket_can_be_issued_attached_and_redeemed() -> Result {
    use dn7_protocol::v1::{Correlated, exchange::PendingGrant};
    use dn7_types::SessionTicket;
    let max = SessionTicket::MAX_JSON_BYTES;
    let mut response = http::decode_issued(ISSUED.as_bytes())?;
    let ticket = format!("{}\n", "x".repeat(max - 4));
    response.ticket = ticket.parse()?;
    let issued = http::decode_issued(&http::encode_issued(&response)?)?;
    let attach = terminal::ClientMessage::Attach(Correlated {
        request_id: "b44ac0fc-85b9-4c86-ab99-012f2700d6bb".parse()?,
        payload: terminal::Attach {
            session_id: issued.session_id,
            ticket: issued.ticket,
        },
    });
    let terminal::ClientMessage::Attach(attach) =
        terminal::decode_client(&terminal::encode_client(&attach)?)?
    else {
        return Err("expected attach".into());
    };
    let (_, exchange) =
        PendingGrant::begin(attach, "94bd0ec6-8bde-4bee-b3e6-88298c2c8e94".parse()?)?;
    let raw = control::encode_relay(&control::RelayMessage::Redeem(exchange))?;
    let control::RelayMessage::Redeem(redeem) = control::decode_relay(&raw)? else {
        return Err("expected redeem".into());
    };
    assert_eq!(redeem.payload.session_id, issued.session_id);
    assert!(redeem.payload.ticket.expose_secret() == ticket);
    Ok(())
}

#[test]
fn oversized_tickets_are_rejected_in_each_direction() -> Result {
    use dn7_types::SessionTicket;
    let redeem = include_str!("../../../contracts/v1/fixtures/valid/upstream/redeem.json");
    let oversize = "x".repeat(SessionTicket::MAX_JSON_BYTES - 1);
    let replace = |raw: &str| raw.replace("EXAMPLE_ONLY", &oversize);
    assert!(http::decode_issued(replace(ISSUED).as_bytes()).is_err());
    assert!(terminal::decode_client(replace(ATTACH).as_bytes()).is_err());
    assert!(control::decode_relay(replace(redeem).as_bytes()).is_err());
    let mut original: serde_json::Value = serde_json::from_str(ISSUED)?;
    original["relay_url"] = "wss://relay.test/ws/v1/terminal".into();
    original["ticket"] = "x".repeat(16_233).into();
    let raw = serde_json::to_vec(&original)?;
    assert_eq!(raw.len(), MAX_JSON_BYTES);
    assert!(matches!(
        http::decode_issued(&raw),
        Err(CodecError::InvalidMessage)
    ));
    Ok(())
}

#[test]
fn arbitrary_pty_bytes_round_trip_without_a_copy() -> Result {
    let raw = b"\x1b[31m\x03\x00\xff\xe4\xb8\xad\r\n";
    let mut seen = Vec::new();
    for fragment in raw.chunks(2) {
        let checked = terminal::validate_chunk(fragment)?;
        assert_eq!(checked.as_ptr(), fragment.as_ptr());
        seen.extend_from_slice(checked);
    }
    assert_eq!(seen, raw);
    let data = vec![0x80; MAX_BINARY_BYTES + 1];
    assert!(terminal::validate_chunk(&data[..MAX_BINARY_BYTES]).is_ok());
    assert_eq!(terminal::validate_chunk(&data), Err(CodecError::TooLarge));
    Ok(())
}

#[test]
fn direction_and_version_are_checked_before_dispatch() {
    assert!(matches!(
        control::decode_relay(ATTACH.as_bytes()),
        Err(CodecError::UnexpectedType)
    ));
    assert!(matches!(
        terminal::decode_relay(ATTACH.as_bytes()),
        Err(CodecError::UnexpectedType)
    ));
    assert!(matches!(
        terminal::decode_client(GRANT.as_bytes()),
        Err(CodecError::UnexpectedType)
    ));
    let raw = br#"{"v":2,"type":"session.close","payload":{"reason":"user"}}"#;
    assert!(matches!(
        terminal::decode_client(raw),
        Err(CodecError::UnsupportedVersion)
    ));
}

#[test]
fn control_text_preserves_raw_field_rules_and_hides_secret_values() -> Result {
    let decoded = terminal::decode_client(ATTACH.as_bytes())?;
    assert!(!format!("{decoded:?}").contains("EXAMPLE_ONLY"));
    for raw in [
        r#"{"v":1,"type":"terminal.ack","request_id":null,"payload":{"consumed_bytes":"0"}}"#,
        r#"{"v":1,"type":"terminal.ack","payload":{"consumed_bytes":"0"},"payload":{}}"#,
        r#"{"v":1,"type":"terminal.ack","ty\u0070e":"terminal.ack","payload":{"consumed_bytes":"0"}}"#,
        r#"{"v":1,"type":"session.close","payload":{"reason":{"user":null}}}"#,
        r#"{"v":1.0,"type":"session.close","payload":{"reason":"user"}}"#,
        r#"{"v":1,"type":"session.close","payload":{"reason":"user"}}{}"#,
        r#"{"v":1,"type":"session.close","payload":{"reason":"user"},"extra":"EXAMPLE_ONLY"}"#,
        r#"[1,"session.close",{"reason":"user"}]"#,
    ] {
        assert!(
            terminal::decode_client(raw.as_bytes())
                .is_err_and(|error| !format!("{error:?}").contains("EXAMPLE_ONLY")),
            "{raw}"
        );
    }
    let raw = b"{\"v\":1,\"type\":\"session.close\",\"payload\":{\"reason\":\"\xff\"}}";
    assert!(terminal::decode_client(raw).is_err());
    Ok(())
}

#[test]
fn ready_cannot_override_dimensions_or_credit() -> Result {
    for invalid in [
        READY.replace("\"cols\": 137", "\"cols\": 1.0"),
        READY.replace("\"rows\": 43", "\"rows\": 0"),
        READY.replace("\"rows\": 43", "\"rows\": 43, \"rows\": 42"),
        READY.replace("\"rows\": 43", "\"rows\": 43, \"extra\": true"),
        READY.replace("262144", "0"),
        READY.replace("262144", "262145"),
    ] {
        assert!(
            terminal::decode_relay(invalid.as_bytes()).is_err(),
            "{invalid}"
        );
    }
    let mut msg = terminal::decode_relay(READY.as_bytes())?;
    let terminal::RelayMessage::Ready(ready) = &mut msg else {
        return Err("expected ready".into());
    };
    ready.payload.output_window_bytes = NonZeroU32::try_from(OUTPUT_WINDOW_BYTES + 1)?;
    assert!(terminal::encode_relay(&msg).is_err());
    Ok(())
}

#[test]
fn grants_require_authorized_fields_and_public_ssh_shape() -> Result {
    for invalid in [
        GRANT.replace("\"terminal\",", "{\"terminal\":null},"),
        GRANT.replace("\"public_ssh\"", "\"agent\""),
        GRANT.replace("\"public_ssh\"", "\"public_ssh\", \"agent_id\":\"extra\""),
        GRANT.replace("\"host.example.invalid\"", "\"user@host.example.invalid\""),
        GRANT.replace("\"port\": 22", "\"port\": 0"),
        GRANT.replace("\"pinned\"", "\"unknown\""),
        GRANT.replace("\"pinned\"", "\"pinned\", \"credential\":\"EXAMPLE_ONLY\""),
        GRANT.replace("\"budget-example\"", "\"\""),
        GRANT.replace("60000", "0"),
        GRANT.replace("\"config_version\": \"1\"", "\"config_version\": 1"),
    ] {
        assert!(
            control::decode_server(invalid.as_bytes()).is_err(),
            "{invalid}"
        );
    }
    let mut unknown: serde_json::Value = serde_json::from_str(GRANT)?;
    unknown["payload"]["host_key_policy"] = serde_json::json!({"kind":"unknown"});
    let msg = control::decode_server(&serde_json::to_vec(&unknown)?)?;
    assert_eq!(control::decode_server(&control::encode_server(&msg)?)?, msg);
    Ok(())
}

#[test]
fn addresses_reject_malformed_a_labels_and_raw_unicode_in_both_directions() -> Result {
    let mut issued = http::decode_issued(ISSUED.as_bytes())?;
    let mut grant = control::decode_server(GRANT.as_bytes())?;
    for name in [
        "xn--a.example.invalid",
        "ssh.XN--A.example.invalid",
        "xn--ab-m1t.example.invalid", // ZWJ without a valid context
        "xn--a-0hc.example.invalid",  // mixed LTR and RTL within a label
        "bücher.example.invalid",
    ] {
        issued.relay_url = format!("wss://{name}/ws/v1/terminal");
        assert_eq!(
            http::encode_issued(&issued),
            Err(CodecError::InvalidMessage)
        );
        let raw = ISSUED.replace("relay.example.invalid", name);
        assert!(matches!(
            http::decode_issued(raw.as_bytes()),
            Err(CodecError::InvalidMessage)
        ));

        let control::ServerMessage::Accepted(msg) = &mut grant else {
            return Err("expected accepted grant".into());
        };
        let control::Target::PublicSsh { host, .. } = &mut msg.payload.target;
        *host = name.into();
        assert_eq!(
            control::encode_server(&grant),
            Err(CodecError::InvalidMessage)
        );
        let raw = GRANT.replace("host.example.invalid", name);
        assert_eq!(
            control::decode_server(raw.as_bytes()),
            Err(CodecError::InvalidMessage)
        );
    }
    Ok(())
}

#[test]
fn session_responses_accept_only_the_v1_wss_endpoint() -> Result {
    let mut issued = http::decode_issued(ISSUED.as_bytes())?;
    for url in [
        "wss://relay.example.invalid:8443/ws/v1/terminal",
        "wss://relay.XN--BCHER-KVA.example.invalid:8443/ws/v1/terminal",
        "wss://[2001:db8::1]/ws/v1/terminal",
    ] {
        issued.relay_url = url.into();
        assert_eq!(
            http::decode_issued(&http::encode_issued(&issued)?)?.relay_url,
            url
        );
    }
    for url in [
        "ws://relay.example.invalid/ws/v1/terminal",
        "wss://relay.example.invalid/ws/v2/terminal",
        "wss://relay.example.invalid/ws/v1/terminal?ticket=EXAMPLE_ONLY",
        "wss://user@relay.example.invalid/ws/v1/terminal",
        "wss://relay.example.invalid:65536/ws/v1/terminal",
        "wss://relay.example.invalid:0/ws/v1/terminal",
        "wss:///ws/v1/terminal",
        "wss://[not-ip]/ws/v1/terminal",
    ] {
        issued.relay_url = url.into();
        assert!(http::encode_issued(&issued).is_err(), "{url}");
        let raw = ISSUED.replace("wss://relay.example.invalid/ws/v1/terminal", url);
        assert!(http::decode_issued(raw.as_bytes()).is_err(), "{url}");
    }
    Ok(())
}
