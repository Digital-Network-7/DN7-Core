use super::{MAX_BYTES, VERSION, model::*};
use dn7_types::RequestId;
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{MapAccess, Visitor, value::MapAccessDeserializer},
};
use serde_json::value::RawValue;
use std::{fmt, marker::PhantomData};
use thiserror::Error;

/// The authenticated sender determines which variants may be decoded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    /// Relay to Server.
    Up,
    /// Server to Relay.
    Down,
}
/// A redacted wire error. Untrusted fields never appear in diagnostics.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Error)]
pub enum Error {
    /// Message too large.
    #[error("oversized metering message")]
    Oversize,
    /// Malformed field, shape, time or arithmetic.
    #[error("invalid metering message")]
    Invalid,
    /// Invalid version, role, message type or correlation.
    #[error("unexpected metering envelope")]
    Unexpected,
}
/// One validated RPC or a server stop notification.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Message {
    /// Exactly one correlation for RPCs. The stop notification omits it.
    pub request_id: Option<RequestId>,
    /// Typed metering payload.
    pub body: Body,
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

fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

// A serde struct may otherwise accept a positional array. Retain the
// original map so duplicate fields are visible to the typed decoder.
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

fn object<'a, T: Deserialize<'a>>(raw: &'a [u8]) -> Result<T, Error> {
    if raw.len() > MAX_BYTES {
        return Err(Error::Oversize);
    }
    if !raw.trim_ascii_start().starts_with(b"{") {
        return Err(Error::Invalid);
    }
    serde_json::from_slice(raw).map_err(|_| Error::Invalid)
}

fn frame(raw: &[u8]) -> Result<Frame<&RawValue>, Error> {
    let frame: Frame<&RawValue> = object(raw)?;
    if frame.v != VERSION {
        return Err(Error::Unexpected);
    }
    Ok(frame)
}

macro_rules! messages {
    ($($variant:ident($payload:ty) => $role:ident, $wire:literal, $correlated:literal;)+) => {
        /// Each payload has one direction on the metering connection.
        #[derive(Clone,Debug,Eq,PartialEq)]
        pub enum Body {
            $(
                #[doc=concat!("\u{60}",$wire,"\u{60} on ",stringify!($role),".")]
                $variant($payload),
            )+
        }
        impl Body {
            /// Required transport role.
            pub fn direction(&self)->Direction{
                match self { $(Self::$variant(_)=>Direction::$role,)+ }
            }
            fn parse(direction:Direction,frame:&Frame<&RawValue>)->Result<Self,Error>{
                match (direction,frame.kind.as_str(),frame.request_id.is_some()){
                    $((Direction::$role,$wire,$correlated)=>object(frame.payload.get().as_bytes()).map(Self::$variant),)+
                    _=>Err(Error::Unexpected)
                }
            }
            fn bytes(&self,request_id:Option<RequestId>)->Result<Vec<u8>,Error>{
                match self {
                  $(Self::$variant(payload)=>{
                      if request_id.is_some()!=$correlated{return Err(Error::Unexpected)}
                      serde_json::to_vec(&Frame {v:VERSION,kind:$wire.to_owned(),request_id,payload}).map_err(|_|Error::Invalid)
                  },)+
                }
            }
        }
    };
}

pub(super) fn optional_object<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    object_field(d).map(Some)
}

messages! {
    Open(Open)=>Up,"meter.open",true;
    Ready(Control)=>Down,"meter.ready",true;
    Acquire(Acquire)=>Up,"meter.acquire",true;
    Granted(Granted)=>Down,"meter.granted",true;
    Renew(Scope)=>Up,"meter.renew",true;
    Renewed(Allocation)=>Down,"meter.renewed",true;
    Report(Report)=>Up,"meter.report",true;
    Recorded(Report)=>Down,"meter.recorded",true;
    Return(Return)=>Up,"meter.return",true;
    Returned(Return)=>Down,"meter.returned",true;
    Denied(Denied)=>Down,"meter.denied",true;
    Stop(Scope)=>Down,"meter.stop",false;
}

impl Body {
    fn validate(&self) -> Result<(), Error> {
        match self {
            Self::Open(_) | Self::Ready(_) | Self::Denied(_) => Ok(()),
            Self::Acquire(v) => {
                if valid_ref(&v.budget_ref) {
                    Ok(())
                } else {
                    Err(Error::Invalid)
                }
            }
            Self::Granted(v) => v.allocation.validate(),
            Self::Renewed(v) => v.validate(),
            Self::Report(v) | Self::Recorded(v) => v.validate(),
            Self::Return(v) | Self::Returned(v) => v.validate(),
            Self::Renew(scope) | Self::Stop(scope) => scope.validate(),
        }
    }
    /// Full owning generation, absent only before registration completes.
    pub fn control(&self) -> Option<Control> {
        Some(match self {
            Self::Open(_) => return None,
            Self::Ready(c) => *c,
            Self::Acquire(a) => a.control,
            Self::Granted(g) => g.allocation.scope.control(),
            Self::Renew(s) | Self::Stop(s) => s.control(),
            Self::Renewed(a) => a.scope.control(),
            Self::Report(r) | Self::Recorded(r) => r.task.scope.control(),
            Self::Return(r) | Self::Returned(r) => r.scope.control(),
            Self::Denied(d) => d.control,
        })
    }
}
impl Message {
    /// Match the full request. For renewal, compare the original allocation
    /// separately with [Allocation::same_share] and keep its old deadline.
    pub fn is_reply_to(&self, request: &Self) -> bool {
        if self.request_id.is_none()
            || self.request_id != request.request_id
            || request.body.direction() != Direction::Up
        {
            return false;
        }
        match (&self.body, &request.body) {
            (Body::Ready(c), Body::Open(o)) => {
                c.relay_id == o.relay_id && c.instance_id == o.instance_id
            }
            (Body::Granted(g), Body::Acquire(q)) => {
                g.task_id == q.task_id
                    && g.kind == q.kind
                    && g.allocation.scope.control() == q.control
                    && g.allocation.budget_ref == q.budget_ref
            }
            (Body::Renewed(a), Body::Renew(s)) => a.scope == *s,
            (Body::Recorded(a), Body::Report(r)) => a == r,
            (Body::Returned(a), Body::Return(r)) => a == r,
            (Body::Denied(n), other) => other.control() == Some(n.control),
            _ => false,
        }
    }
}
fn parsed(direction: Direction, frame: &Frame<&RawValue>) -> Result<Message, Error> {
    let body = Body::parse(direction, frame)?;
    body.validate()?;
    Ok(Message {
        request_id: frame.request_id,
        body,
    })
}

/// Decode one bounded original UTF-8 text frame. No other protocol is tried.
pub fn decode(direction: Direction, raw: &[u8]) -> Result<Message, Error> {
    parsed(direction, &frame(raw)?)
}

/// Encode a complete validated message. Never persist or log the returned bytes.
pub fn encode(direction: Direction, msg: &Message) -> Result<Vec<u8>, Error> {
    if direction != msg.body.direction() {
        return Err(Error::Unexpected);
    }
    msg.body.validate()?;
    let bytes = msg.body.bytes(msg.request_id)?;
    if bytes.len() > MAX_BYTES {
        return Err(Error::Oversize);
    }
    Ok(bytes)
}
