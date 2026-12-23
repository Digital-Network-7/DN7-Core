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
