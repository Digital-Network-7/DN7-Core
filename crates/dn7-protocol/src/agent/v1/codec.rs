use super::{MAX_BYTES, VERSION, model::*};
use dn7_types::RequestId;
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{DeserializeOwned, IntoDeserializer, MapAccess, Visitor, value::MapAccessDeserializer},
};
use serde_json::value::RawValue;
use std::{fmt, marker::PhantomData};
use thiserror::Error;

/// The authenticated endpoint chooses this value, not the message sender.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    /// New installation to Server.
    EnrollmentRequest,
    /// Server to the pending installation.
    EnrollmentReply,
    /// Authenticated account holder to Server.
    OwnerRequest,
    /// Server to the authenticated account holder.
    OwnerReply,
    /// Authenticated installation to Server.
    ControlRequest,
    /// Server to the currently registered installation.
    ControlReply,
}

/// Local failure without echoing wire text or sensitive fields.
#[derive(Debug, Clone, Copy, Error, Eq, PartialEq)]
pub enum CodecError {
    /// Message exceeds the complete envelope limit.
    #[error("agent message exceeds limit")]
    Oversize,
    /// Invalid JSON, unexpected fields or invalid field values.
    #[error("invalid agent message")]
    Invalid,
    /// Unknown major version.
    #[error("unsupported agent version")]
    Version,
    /// Type is not supported on this role or transport.
    #[error("unexpected agent message type")]
    Direction,
    /// Only one-way events omit request_id.
    #[error("invalid agent correlation")]
    Correlation,
}

/// A message's correlation and typed body. Encode with [encode] before delivery.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Message {
    /// Required for request/reply exchanges and absent on asynchronous events.
    pub request_id: Option<RequestId>,
    /// Typed payload.
    pub body: Body,
}

// Each variant is registered once. Direction, name, correlation and payload
// type are shared between the inbound and outbound paths.
macro_rules! bodies {
    ($($name:ident($body:ty) => $direction:ident, $kind:literal, $correlated:literal;)+) => {
        /// Permitted operations across the three distinct transports.
        #[derive(Debug, Clone, Eq, PartialEq)]
        pub enum Body {
            $(
                #[doc = concat!("\u{60}",$kind,"\u{60} on ", stringify!($direction),".")]
                $name($body),
            )+
        }

        impl Body {
            /// The one role and transport allowed to send this operation.
            pub fn direction(&self) -> Direction {
                match self { $(Self::$name(_) => Direction::$direction,)+ }
            }
            fn parse(direction: Direction, frame: &Frame<&RawValue>) -> Result<Self, CodecError> {
                match (direction, frame.kind.as_str()) {
                    $((Direction::$direction, $kind) => {
                        correlation(frame.request_id, $correlated)?;
                        parse_object(frame.payload.get().as_bytes()).map(Self::$name)
                    },)+
                    _ => Err(CodecError::Direction)
                }
            }
            fn bytes(&self, id: Option<RequestId>) -> Result<Vec<u8>, CodecError> {
                match self {
                    $(Self::$name(value) => {
                        correlation(id, $correlated)?;
                        serde_json::to_vec(&Frame {
                            v: VERSION,
                            kind: $kind.to_owned(),
                            request_id: id,
                            payload: value,
                        }).map_err(|_| CodecError::Invalid)
                    },)+
                }
            }
        }
    };
}

bodies! {
    PairingStart(Start) => EnrollmentRequest, "pairing.start", true;
    PairingPending(Pending) => EnrollmentReply, "pairing.pending", true;
    PairingBound(Bound) => EnrollmentReply, "pairing.bound", false;
    EnrollmentError(Failure) => EnrollmentReply, "pairing.error", true;
    PairingPreview(Preview) => OwnerRequest, "pairing.preview", true;
    PairingPreviewed(Previewed) => OwnerReply, "pairing.previewed", true;
    PairingConfirm(Confirm) => OwnerRequest, "pairing.confirm", true;
    PairingConfirmed(Bound) => OwnerReply, "pairing.confirmed", true;
    Revoke(Binding) => OwnerRequest, "agent.revoke", true;
    RevokeConfirmed(Binding) => OwnerReply, "agent.revoke_confirmed", true;
    OwnerError(Failure) => OwnerReply, "owner.error", true;
    Register(Register) => ControlRequest, "agent.register", true;
    Registered(Registered) => ControlReply, "agent.registered", true;
    Heartbeat(Heartbeat) => ControlRequest, "agent.heartbeat", true;
    Received(Received) => ControlReply, "agent.received", true;
    Revoked(Control) => ControlReply, "agent.revoked", false;
    ControlError(Failure) => ControlReply, "agent.error", true;
}

impl Body {
    fn validate(&self) -> Result<(), CodecError> {
        let accepted = match self {
            Self::PairingStart(p) => valid_name(&p.device_name),
            Self::PairingPreviewed(p) => p.valid(),
            Self::PairingConfirm(p) => p.confirm,
            Self::Register(p) => p.valid(),
            Self::Heartbeat(p) => {
                p.seq.get() != 0 && p.metrics.as_ref().is_none_or(Metrics::is_valid)
            }
            Self::Received(p) => p.seq.get() != 0,
            Self::EnrollmentError(p) | Self::ControlError(p) | Self::OwnerError(p) => {
                p.code == FailureCode::Busy || p.retry_after_ms.is_none()
            }
            Self::PairingPending(_)
            | Self::PairingBound(_)
            | Self::PairingPreview(_)
            | Self::PairingConfirmed(_)
            | Self::Revoke(_)
            | Self::RevokeConfirmed(_)
            | Self::Registered(_)
            | Self::Revoked(_) => true,
        };
        accepted.then_some(()).ok_or(CodecError::Invalid)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame<T> {
    v: u32,
    #[serde(rename = "type")]
    kind: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    request_id: Option<RequestId>,
    payload: T,
}

fn correlation(id: Option<RequestId>, required: bool) -> Result<(), CodecError> {
    (id.is_some() == required)
        .then_some(())
        .ok_or(CodecError::Correlation)
}

fn parse_object<'a, T: Deserialize<'a>>(raw: &'a [u8]) -> Result<T, CodecError> {
    if !raw.trim_ascii_start().starts_with(b"{") {
        return Err(CodecError::Invalid);
    }
    serde_json::from_slice(raw).map_err(|_| CodecError::Invalid)
}

// serde derives for structs may accept positional arrays. Force map input
// at each nested object boundary without materializing duplicate-dropping maps.
pub(super) fn object_field<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<T, D::Error> {
    struct Object<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Object<T> {
        type Value = T;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an object")
        }
        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
            T::deserialize(MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(Object(PhantomData))
}
pub(super) fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
pub(super) fn present_object<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    object_field(d).map(Some)
}
pub(super) fn string_enum<'de, T: DeserializeOwned, D: Deserializer<'de>>(
    d: D,
) -> Result<T, D::Error> {
    T::deserialize(String::deserialize(d)?.into_deserializer())
}

/// Decode the original complete UTF-8 message. Reject duplicate names, unknown
/// fields, positional substitutes, explicit nulls and non-integer numeric tokens.
pub fn decode(direction: Direction, raw: &[u8]) -> Result<Message, CodecError> {
    if raw.len() > MAX_BYTES {
        return Err(CodecError::Oversize);
    }
    let frame: Frame<&RawValue> = parse_object(raw)?;
    if frame.v != VERSION {
        return Err(CodecError::Version);
    }
    let body = Body::parse(direction, &frame)?;
    body.validate()?;
    Ok(Message {
        request_id: frame.request_id,
        body,
    })
}

/// Validate a typed message before emitting one complete envelope.
pub fn encode(direction: Direction, msg: &Message) -> Result<Vec<u8>, CodecError> {
    if direction != msg.body.direction() {
        return Err(CodecError::Direction);
    }
    msg.body.validate()?;
    let bytes = msg.body.bytes(msg.request_id)?;
    if bytes.len() > MAX_BYTES {
        return Err(CodecError::Oversize);
    }
    Ok(bytes)
}

impl Message {
    /// Correlate a reply with one pending request on the same authenticated
    /// connection. Errors correlate only within the originating role. The
    /// caller removes the request exactly once and enforces its own deadline.
    pub fn is_reply_to(&self, request: &Self) -> bool {
        use Body::*;
        if self.request_id.is_none()
            || self.request_id != request.request_id
            || self.body.validate().is_err()
            || request.body.validate().is_err()
        {
            return false;
        }
        match (&request.body, &self.body) {
            (PairingStart(_), PairingPending(_) | EnrollmentError(_))
            | (PairingPreview(_) | PairingConfirm(_) | Revoke(_), OwnerError(_))
            | (Register(_) | Heartbeat(_), ControlError(_)) => true,
            (PairingPreview(a), PairingPreviewed(b)) => a.replace == b.replace,
            (PairingConfirm(a), PairingConfirmed(b)) => a.pairing_id == b.pairing_id,
            (Revoke(a), RevokeConfirmed(b)) => a == b,
            (Register(a), Registered(b)) => {
                a.binding == b.control.binding && a.boot_id == b.control.boot_id
            }
            (Heartbeat(a), Received(b)) => a.control == b.control && a.seq == b.seq,
            _ => false,
        }
    }
}
