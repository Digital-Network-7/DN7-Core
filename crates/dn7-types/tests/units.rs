//! Check field units and precision at the JSON boundary.

use dn7_types::{
    BasisPoints, BitsPerSecond, ByteCount, ByteOffset, InvalidBasisPoints, InvalidCounter,
    Milliseconds, SequenceNumber,
};

#[test]
fn all_large_units_preserve_every_digit() -> serde_json::Result<()> {
    for number in [0, 1, 1 << 53, (1 << 53) + 1, u64::MAX] {
        let json = format!(r#""{number}""#);
        let count = serde_json::from_str::<ByteCount>(&json)?;
        assert_eq!(count.get(), number);
        assert_eq!(serde_json::to_string(&count)?, json);
        let offset = ByteOffset::new(number);
        assert_eq!(serde_json::to_string(&offset)?, json);
        assert_eq!(serde_json::from_str::<ByteOffset>(&json)?, offset);
        let sequence = SequenceNumber::new(number);
        assert_eq!(serde_json::to_string(&sequence)?, json);
        assert_eq!(serde_json::from_str::<SequenceNumber>(&json)?, sequence);
        let rate = BitsPerSecond::new(number);
        assert_eq!(serde_json::to_string(&rate)?, json);
        assert_eq!(serde_json::from_str::<BitsPerSecond>(&json)?, rate);
    }
    Ok(())
}

#[test]
fn counters_require_canonical_unsigned_decimal() -> serde_json::Result<()> {
    for text in [
        "",
        "00",
        "01",
        " 1",
        "1 ",
        "+1",
        "-0",
        "-1",
        "1.0",
        "1e0",
        "１",
        "1_000",
        "18446744073709551616",
        "100000000000000000000",
    ] {
        assert_eq!(text.parse::<ByteCount>(), Err(InvalidCounter), "{text:?}");
        let json = serde_json::to_string(text)?;
        assert!(serde_json::from_str::<ByteCount>(&json).is_err(), "{json}");
    }
    for raw in ["1", "0", "1.0", "true", "null", "[1]", "{}"] {
        assert!(
            serde_json::from_str::<SequenceNumber>(raw).is_err(),
            "{raw}"
        );
    }
    Ok(())
}

#[test]
fn basis_points_are_bounded_integers() -> Result<(), Box<dyn std::error::Error>> {
    for value in [0, 1, 9999, 10_000] {
        let ratio = BasisPoints::try_from(value)?;
        assert_eq!(ratio.get(), value);
        let raw = serde_json::to_string(&ratio)?;
        assert_eq!(raw, value.to_string());
        assert_eq!(serde_json::from_str::<BasisPoints>(&raw)?, ratio);
    }
    assert_eq!(BasisPoints::try_from(10_001), Err(InvalidBasisPoints));
    for raw in ["-1", "10001", "65536", "1.0", "1e0", r#""1""#, "[1]"] {
        assert!(serde_json::from_str::<BasisPoints>(raw).is_err(), "{raw}");
    }
    Ok(())
}

#[test]
fn milliseconds_use_unsigned_json_numbers() -> serde_json::Result<()> {
    for value in [0, 60_000, u32::MAX] {
        let raw = serde_json::to_string(&Milliseconds::new(value))?;
        assert_eq!(raw, value.to_string());
        assert_eq!(serde_json::from_str::<Milliseconds>(&raw)?.get(), value);
    }
    for raw in ["-1", "4294967296", "1.0", "1e0", r#""1""#] {
        assert!(serde_json::from_str::<Milliseconds>(raw).is_err(), "{raw}");
    }
    Ok(())
}
