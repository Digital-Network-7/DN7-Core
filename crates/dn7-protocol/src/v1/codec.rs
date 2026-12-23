use dn7_types::RequestId;
use std::{fmt, marker::PhantomData};

use serde::de::{
    DeserializeOwned, IntoDeserializer, MapAccess, Visitor, value::MapAccessDeserializer,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;
use thiserror::Error;

use super::{Correlated, Failure, MAX_JSON_BYTES, kind};

/// Local codec errors never include message bytes, keys or credentials.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum CodecError {
    /// The message exceeds its text or binary budget.
    #[error("message exceeds the configured limit")]
    TooLarge,
    /// Malformed JSON, invalid fields or a value outside its domain.
    #[error("invalid message")]
    InvalidMessage,
    /// A version other than 1.
    #[error("unsupported protocol version")]
    UnsupportedVersion,
    /// Unknown operation or an operation from the wrong direction.
    #[error("unsupported message for this direction")]
    UnexpectedType,
    /// An event carried an ID, or a request or response omitted it.
    #[error("invalid request correlation")]
    InvalidCorrelation,
    /// The payload cannot be represented on the wire.
    #[error("cannot serialize message")]
    Encode,
}

// Reject positional arrays. Parse original bytes so duplicate keys and
// numeric tokens survive until their destination types validate them.
pub(super) fn object<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, CodecError> {
    if bytes.len() > MAX_JSON_BYTES {
        return Err(CodecError::TooLarge);
    }
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(CodecError::InvalidMessage);
    }
    serde_json::from_slice(bytes).map_err(|_| CodecError::InvalidMessage)
}

pub(super) fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, CodecError> {
    let bytes = serde_json::to_vec(value).map_err(|_| CodecError::Encode)?;
    if bytes.len() > MAX_JSON_BYTES {
        return Err(CodecError::TooLarge);
    }
    Ok(bytes)
}

// Internally tagged enums also accept positional arrays by default. Require
// an object and forward each entry without collapsing duplicate field names.
pub(super) fn tagged_object<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    struct Object<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Object<T> {
        type Value = T;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a tagged object")
        }

        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
            T::deserialize(MapAccessDeserializer::new(map))
        }
    }
    deserializer.deserialize_map(Object(PhantomData))
}

// Explicit null is different from an absent optional field.
pub(super) fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

// Unit enums would otherwise also accept e.g. {"terminal":null}.
pub(super) fn string_enum<'de, T: DeserializeOwned, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    T::deserialize(String::deserialize(deserializer)?.into_deserializer())
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Frame<T> {
    v: u32,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    request_id: Option<RequestId>,
    payload: T,
}

impl<'a> Frame<&'a RawValue> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, CodecError> {
        let frame: Self = object(bytes)?;
        if frame.v != super::VERSION {
            return Err(CodecError::UnsupportedVersion);
        }
        Ok(frame)
    }

    fn body<T: DeserializeOwned>(&self) -> Result<T, CodecError> {
        object(self.payload.get().as_bytes())
    }

    pub fn correlated<T: DeserializeOwned>(&self) -> Result<Correlated<T>, CodecError> {
        Ok(Correlated {
            request_id: self.request_id.ok_or(CodecError::InvalidCorrelation)?,
            payload: self.body()?,
        })
    }

    pub fn event<T: DeserializeOwned>(&self) -> Result<T, CodecError> {
        if self.request_id.is_some() {
            return Err(CodecError::InvalidCorrelation);
        }
        self.body()
    }

    pub fn failure(&self) -> Result<Failure, CodecError> {
        Ok(Failure {
            request_id: self.request_id,
            payload: self.body()?,
        })
    }
}

fn frame<T: Serialize>(
    kind: &str,
    request_id: Option<RequestId>,
    payload: &T,
) -> Result<Vec<u8>, CodecError> {
    encode(&Frame {
        v: super::VERSION,
        kind: kind.to_owned(),
        request_id,
        payload,
    })
}

pub(super) fn correlated<T: Serialize>(
    kind: &str,
    msg: &Correlated<T>,
) -> Result<Vec<u8>, CodecError> {
    frame(kind, Some(msg.request_id), &msg.payload)
}

pub(super) fn event<T: Serialize>(kind: &str, msg: &T) -> Result<Vec<u8>, CodecError> {
    frame(kind, None, msg)
}

pub(super) fn failure(msg: &Failure) -> Result<Vec<u8>, CodecError> {
    frame(kind::ERROR, msg.request_id, &msg.payload)
}
