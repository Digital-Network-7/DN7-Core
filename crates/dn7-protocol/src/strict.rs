//! Object-only JSON decoding at a bounded, untrusted byte boundary.
//!
//! Apply the protocol's own byte limit before calling [from_slice]. A
//! structural pass rejects duplicate keys (including escaped spellings)
//! anywhere, even in maps and nested raw payloads. The typed pass sees the
//! original bytes. It can borrow strings and retains integer token checks.
//! Use closed structs with `deny_unknown_fields` and mark every object-valued
//! field with [object], [optional_object] or [objects] as appropriate.

use serde::{
    Deserialize, Deserializer,
    de::{Error as _, MapAccess, SeqAccess, Visitor, value::MapAccessDeserializer},
};
use std::{collections::HashSet, fmt, marker::PhantomData};

/// Opaque rejection. Input bytes, field names and field values stay private.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("invalid JSON object")]
pub struct InvalidObject;

/// A struct that must be encoded as a map, never a positional array.
/// This adapter preserves the original map access for typed deserializers.
/// Use [from_slice] at the outer boundary for full-document duplicate checks.
pub struct Object<T>(pub T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        struct OnlyMap<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for OnlyMap<T> {
            type Value = Object<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }
        de.deserialize_map(OnlyMap(PhantomData))
    }
}

/// Deserialize a mandatory object-valued field.
pub fn object<'de, D: Deserializer<'de>, T: Deserialize<'de>>(de: D) -> Result<T, D::Error> {
    Object::deserialize(de).map(|Object(value)| value)
}

/// For fields with a Serde default. An omitted member is absent. Explicit
/// null and positional arrays are rejected.
pub fn optional_object<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    de: D,
) -> Result<Option<T>, D::Error> {
    object(de).map(Some)
}

/// Deserialize a list where every element must be an object.
pub fn objects<'de, D: Deserializer<'de>, T: Deserialize<'de>>(de: D) -> Result<Vec<T>, D::Error> {
    Vec::<Object<T>>::deserialize(de).map(|items| items.into_iter().map(|Object(v)| v).collect())
}

/// Decode an unambiguous top-level object directly into the requested type.
pub fn from_slice<'de, T: Deserialize<'de>>(raw: &'de [u8]) -> Result<T, InvalidObject> {
    // Typed structs reject repeated known members, but raw values and map
    // fields can otherwise collapse input before a nested codec sees it.
    serde_json::from_slice::<Checked>(raw).map_err(|_| InvalidObject)?;
    serde_json::from_slice(raw)
        .map(|Object(v)| v)
        .map_err(|_| InvalidObject)
}

struct Checked;
impl<'de> Deserialize<'de> for Checked {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        de.deserialize_any(Self)
    }
}
impl<'de> Visitor<'de> for Checked {
    type Value = Self;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("unambiguous JSON")
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_str<E>(self, _: &str) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self, A::Error> {
        while seq.next_element::<Self>()?.is_some() {}
        Ok(self)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self, A::Error> {
        let mut names = HashSet::new();
        while let Some(name) = map.next_key::<String>()? {
            if !names.insert(name) {
                return Err(A::Error::custom("duplicate member"));
            }
            map.next_value::<Self>()?;
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, value::RawValue};

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Record {
        n: u64,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Document<'a> {
        #[serde(deserialize_with = "object")]
        child: Record,
        #[serde(default, deserialize_with = "optional_object")]
        backup: Option<Record>,
        #[serde(deserialize_with = "objects")]
        rows: Vec<Record>,
        #[serde(borrow)]
        raw: &'a RawValue,
    }

    #[test]
    fn typed_and_raw_fields_keep_the_original_tokens() -> Result<(), InvalidObject> {
        let bytes =
            br#"{"child":{"n":18446744073709551615},"rows":[{"n":1}],"raw":{"value": 1e2}}"#;
        let parsed: Document<'_> = from_slice(bytes)?;
        assert_eq!(parsed.child.n, u64::MAX);
        assert_eq!(parsed.rows[0].n, 1);
        assert!(parsed.backup.is_none());
        assert_eq!(parsed.raw.get(), r#"{"value": 1e2}"#);
        let with_backup: Document<'_> =
            from_slice(br#"{"child":{"n":0},"rows":[],"backup":{"n":3},"raw":null}"#)?;
        assert_eq!(with_backup.backup.map(|v| v.n), Some(3));
        Ok(())
    }
    #[test]
    fn no_duplicates_before_or_after_escape_decoding() {
        for raw in [
            r#"{"k":1,"k":2}"#,
            r#"{"a":[{},{"k":1,"\u006b":2}]}"#,
            r#"{"x":{"ab":null,"a\u0062":true}}"#,
            r#"{"a":{"nested":[[{"🍊":1,"\ud83c\udf4a":false}]]}}"#,
            r#"{"k":1}{}"#,
            r#"["k",1]"#,
            r#"{} garbage"#,
        ] {
            assert!(from_slice::<Value>(raw.as_bytes()).is_err())
        }
        assert!(from_slice::<Value>(br#"{"a":{"k":0},"b":{"k":1}}"#).is_ok());
    }
    #[test]
    fn rejects_positional_objects_optional_null_unknown_and_duplicate_payloads() {
        for raw in [
            r#"[{"n":1},null,[],null]"#,
            r#"{"child":[1],"rows":[],"raw":null}"#,
            r#"{"child":{"n":1},"rows":[[2]],"raw":null}"#,
            r#"{"child":{"n":1},"backup":null,"rows":[],"raw":null}"#,
            r#"{"child":{"n":1},"backup":[1],"rows":[],"raw":null}"#,
            r#"{"child":{"n":1.0},"rows":[],"raw":null}"#,
            r#"{"child":{"n":1,"other":1},"rows":[],"raw":null}"#,
            r#"{"child":{"n":1},"rows":[],"raw":{"n":1,"n":2}}"#,
        ] {
            assert!(from_slice::<Document<'_>>(raw.as_bytes()).is_err());
        }
    }
}
