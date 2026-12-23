//! UTC timestamps are canonical at both construction boundaries.

use dn7_types::{InvalidTimestamp, UtcTimestamp};

#[test]
fn utc_milliseconds_round_trip() -> Result<(), Box<dyn std::error::Error>> {
    for text in [
        "0000-01-01T00:00:00.000Z",
        "1969-12-31T23:59:59.999Z",
        "1970-01-01T00:00:00.000Z",
        "2024-02-29T12:34:56.001Z",
        "2027-01-01T12:00:30.000Z",
        "9999-12-31T23:59:59.999Z",
    ] {
        let stamp = text.parse::<UtcTimestamp>()?;
        assert_eq!(stamp.to_string(), text);
        assert_eq!(UtcTimestamp::from_unix_millis(stamp.unix_millis())?, stamp);
        let json = serde_json::to_string(&stamp)?;
        assert_eq!(json, serde_json::to_string(text)?);
        assert_eq!(serde_json::from_str::<UtcTimestamp>(&json)?, stamp);
    }
    assert_eq!(
        "1969-12-31T23:59:59.999Z"
            .parse::<UtcTimestamp>()?
            .unix_millis(),
        -1
    );
    Ok(())
}

#[test]
fn timestamps_reject_ambiguous_or_invalid_dates() -> serde_json::Result<()> {
    for text in [
        "2023-02-29T00:00:00.000Z",
        "2024-02-29T24:00:00.000Z",
        "2024-02-29 00:00:00.000Z",
        "2024-02-29t00:00:00.000z",
        "2024-02-29T00:00:00Z",
        "2024-02-29T00:00:00.1234Z",
        "2024-02-29T00:00:00.123+00:00",
        "2016-12-31T23:59:60.000Z",
    ] {
        assert_eq!(text.parse::<UtcTimestamp>(), Err(InvalidTimestamp));
        let json = serde_json::to_string(text)?;
        assert!(
            serde_json::from_str::<UtcTimestamp>(&json).is_err(),
            "{json}"
        );
    }
    assert!(serde_json::from_str::<UtcTimestamp>("0").is_err());
    for value in [i64::MIN, -62_167_219_200_001, 253_402_300_800_000, i64::MAX] {
        assert_eq!(UtcTimestamp::from_unix_millis(value), Err(InvalidTimestamp));
    }
    Ok(())
}
