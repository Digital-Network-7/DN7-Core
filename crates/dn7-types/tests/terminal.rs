//! Check construction and JSON parsing through the same public boundary.

use dn7_types::{InvalidTerminalSize, TerminalSize};

#[test]
fn accepted_dimensions_round_trip() -> Result<(), Box<dyn std::error::Error>> {
    for (cols, rows) in [(1, 1), (137, 43), (1000, 500)] {
        let size = TerminalSize::try_new(cols, rows)?;
        assert_eq!((size.cols(), size.rows()), (cols, rows));
        let raw = format!(r#"{{"rows":{rows},"cols":{cols}}}"#);
        assert_eq!(serde_json::from_str::<TerminalSize>(&raw)?, size);
        let value = serde_json::to_value(size)?;
        assert_eq!(value, serde_json::json!({"cols": cols, "rows": rows}));
    }
    Ok(())
}

#[test]
fn invalid_dimensions_fail_in_code_and_json() {
    use InvalidTerminalSize::{Columns, Rows};
    for (cols, rows, error) in [
        (0, 1, Columns),
        (1001, 1, Columns),
        (u16::MAX, 1, Columns),
        (1, 0, Rows),
        (1, 501, Rows),
        (1, u16::MAX, Rows),
    ] {
        assert_eq!(TerminalSize::try_new(cols, rows), Err(error));
        let raw = format!(r#"{{"cols":{cols},"rows":{rows}}}"#);
        assert!(serde_json::from_str::<TerminalSize>(&raw).is_err(), "{raw}");
    }
}

#[test]
fn json_requires_exactly_two_named_integer_fields() {
    for raw in [
        "null",
        "[1,1]",
        r#"{"cols":1}"#,
        r#"{"rows":1}"#,
        r#"{"rows":1,"cols":1,"cols":1}"#,
        r#"{"rows":1,"cols":1,"r\u006fws":2}"#,
        r#"{"cols":1,"rows":1,"size":1}"#,
        r#"{"cols":65537,"rows":1}"#,
        r#"{"cols":1,"rows":-1}"#,
        r#"{"cols":1.0,"rows":1}"#,
        r#"{"cols":1,"rows":1e0}"#,
        r#"{"cols":"1","rows":1}"#,
        r#"{"cols":true,"rows":1}"#,
    ] {
        assert!(
            serde_json::from_slice::<TerminalSize>(raw.as_bytes()).is_err(),
            "{raw}"
        );
    }
}

#[test]
fn rejected_values_and_unknown_keys_stay_out_of_diagnostics() {
    for raw in [
        r#"{"cols":"private_text","rows":1}"#,
        r#"{"cols":1,"rows":1,"private_text":1}"#,
    ] {
        assert!(
            serde_json::from_str::<TerminalSize>(raw)
                .is_err_and(|error| !error.to_string().contains("private_text"))
        );
    }
}
