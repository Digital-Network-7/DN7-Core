//! Check the boundary between explicit wire values and redacted diagnostics.

use dn7_types::SessionTicket;

#[test]
fn tickets_preserve_the_wire_value_only_on_explicit_access() -> serde_json::Result<()> {
    let json = r#""EXAMPLE_ONLY""#;
    let ticket = serde_json::from_str::<SessionTicket>(json)?;
    assert_eq!(ticket.expose_secret(), "EXAMPLE_ONLY");
    assert_eq!(serde_json::to_string(&ticket)?, json);
    assert_eq!(format!("{ticket:?}"), "SessionTicket([REDACTED])");
    assert!(!format!("{ticket:#?}").contains("EXAMPLE_ONLY"));
    Ok(())
}

#[test]
fn malformed_tickets_are_rejected_without_echoing_input() {
    assert!("".parse::<SessionTicket>().is_err());
    for raw in [r#""""#, "null", "true", "12345678", "[]", "{}"] {
        assert!(
            serde_json::from_str::<SessionTicket>(raw)
                .is_err_and(|e| !e.to_string().contains("12345678"))
        );
    }
}

#[test]
fn compact_ticket_budget_matches_the_serializer() -> serde_json::Result<()> {
    let controls: String = (0..=127u8).map(char::from).collect();
    for prefix in ["", "🖥中", &controls, &"\0".repeat(682)] {
        let padding = SessionTicket::MAX_JSON_BYTES - serde_json::to_vec(prefix)?.len();
        let mut value = format!("{prefix}{}", "a".repeat(padding));
        let encoded = serde_json::to_vec(&value)?;
        assert_eq!(encoded.len(), SessionTicket::MAX_JSON_BYTES);
        assert!(value.parse::<SessionTicket>().is_ok());
        assert!(serde_json::from_slice::<SessionTicket>(&encoded).is_ok());
        value.push('b');
        assert!(value.parse::<SessionTicket>().is_err());
        assert!(serde_json::from_slice::<SessionTicket>(&serde_json::to_vec(&value)?).is_err());
    }
    Ok(())
}
