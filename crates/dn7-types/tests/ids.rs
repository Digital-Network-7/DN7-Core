//! Public API and raw JSON validation tests.

use std::{error::Error, fmt, str::FromStr};

use dn7_types::{
    AccountId, DeviceId, IdentityId, InvalidId, RelayId, RequestId, SessionId, SessionLeaseId,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned, de::value::BytesDeserializer};
use uuid::Uuid;

const VALID: &str = "f47ac10b-58cc-4372-a567-0e02b2c3d479";

#[test]
fn all_id_types_round_trip() -> Result<(), Box<dyn Error>> {
    fn check<T>() -> Result<(), Box<dyn Error>>
    where
        T: FromStr<Err = InvalidId> + TryFrom<Uuid, Error = InvalidId>,
        T: fmt::Debug + fmt::Display + Eq + Serialize + DeserializeOwned,
    {
        let id = VALID.parse::<T>()?;
        assert_eq!(id, T::try_from(Uuid::parse_str(VALID)?)?);
        assert_eq!(id.to_string(), VALID);
        let json = serde_json::to_string(&id)?;
        assert_eq!(json, format!(r#""{VALID}""#));
        assert_eq!(serde_json::from_str::<T>(&json)?, id);
        Ok(())
    }

    check::<AccountId>()?;
    check::<DeviceId>()?;
    check::<IdentityId>()?;
    check::<RelayId>()?;
    check::<SessionId>()?;
    check::<RequestId>()?;
    check::<SessionLeaseId>()
}

#[test]
fn all_rfc_variant_prefixes_are_valid() -> Result<(), Box<dyn Error>> {
    for digit in ['8', '9', 'a', 'b'] {
        let text = format!("00000000-0000-4000-{digit}000-000000000000");
        let id = text.parse::<DeviceId>()?;
        assert_eq!(id.as_uuid(), &Uuid::parse_str(&text)?);
    }
    Ok(())
}

#[test]
fn invalid_uuid_values_fail_at_every_entry_point() -> Result<(), Box<dyn Error>> {
    for text in [
        "00000000-0000-0000-0000-000000000000", // nil
        "f47ac10b-58cc-1372-a567-0e02b2c3d479", // version 1
        "f47ac10b-58cc-7372-a567-0e02b2c3d479", // version 7
        "f47ac10b-58cc-4372-7567-0e02b2c3d479", // NCS variant
        "f47ac10b-58cc-4372-c567-0e02b2c3d479", // Microsoft variant
        "f47ac10b-58cc-4372-e567-0e02b2c3d479", // reserved variant
    ] {
        let uuid = Uuid::parse_str(text)?;
        assert_eq!(DeviceId::try_from(uuid), Err(InvalidId), "{text}");
        assert_eq!(text.parse::<DeviceId>(), Err(InvalidId), "{text}");
        let json = serde_json::to_string(text)?;
        assert!(serde_json::from_str::<DeviceId>(&json).is_err(), "{text}");
    }
    Ok(())
}

#[test]
fn malformed_and_noncanonical_strings_are_rejected() -> Result<(), Box<dyn Error>> {
    for text in [
        "",
        "f47ac10b-58cc-4372-a567-0e02b2c3d47g",
        "F47ac10b-58cc-4372-a567-0e02b2c3d479",
        "f47ac10b58cc4372a5670e02b2c3d479",
        "{f47ac10b-58cc-4372-a567-0e02b2c3d479}",
        "urn:uuid:f47ac10b-58cc-4372-a567-0e02b2c3d479",
        " f47ac10b-58cc-4372-a567-0e02b2c3d479",
        "f47ac10b-58cc-4372-a567-0e02b2c3d479\n",
    ] {
        assert_eq!(text.parse::<DeviceId>(), Err(InvalidId), "{text:?}");
        let json = serde_json::to_string(text)?;
        assert!(serde_json::from_str::<DeviceId>(&json).is_err(), "{text:?}");
    }
    Ok(())
}

#[test]
fn serde_rejects_non_strings_and_byte_slices() -> Result<(), Box<dyn Error>> {
    let uuid = Uuid::parse_str(VALID)?;
    let bytes = serde_json::to_string(uuid.as_bytes())?;
    for json in ["null", "42", "true", "{}", &bytes] {
        assert!(serde_json::from_str::<DeviceId>(json).is_err(), "{json}");
    }
    for bytes in [VALID.as_bytes(), uuid.as_bytes()] {
        let input = BytesDeserializer::<serde::de::value::Error>::new(bytes);
        assert!(DeviceId::deserialize(input).is_err());
    }
    Ok(())
}
