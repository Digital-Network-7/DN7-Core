use super::{LEASE_MS, MAX_BYTES, VERSION, model::*};
use crate::agent::v1 as agent;
use dn7_types::RequestId;
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{MapAccess, Visitor, value::MapAccessDeserializer},
};
use serde_json::value::RawValue;
use std::{fmt, marker::PhantomData};
use thiserror::Error;

/// Authenticated channel and direction. The caller selects this before decoding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    /// Registered Agent to Server.
    AgentUp,
    /// Server to registered Agent.
    AgentDown,
    /// Dedicated route Relay to Server.
    RelayUp,
    /// Server to the authenticated route Relay.
    RelayDown,
    /// Agent to its allocated standby listener.
    StandbyUp,
    /// Standby listener to Agent.
    StandbyDown,
}

/// A redacted validation error. Raw inputs may contain live credentials.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub enum Error {
    /// Exceeds the complete frame limit.
    #[error("route envelope too large")]
    Oversize,
    /// Invalid field, shape, credential or endpoint.
    #[error("invalid route message")]
    Invalid,
    /// Wrong version, type, channel, direction or correlation.
    #[error("unexpected route envelope")]
    Unexpected,
}

/// A complete route message. Tickets and challenges move between owners.
#[derive(Debug, Eq, PartialEq)]
pub struct Message {
    /// Present on every request and response. Absent on notifications.
    pub request_id: Option<RequestId>,
    /// Strictly validated payload.
    pub body: Body,
}

/// Exact dispatch for the registered Agent control channel when both peers
/// have explicitly enabled routes. Other Agent channels never use this enum.
#[derive(Debug, Eq, PartialEq)]
pub enum ControlFrame {
    /// The original Agent V1 codec parsed the untouched input.
    Agent(agent::Message),
    /// A route-specific operation on this same authenticated connection.
    Route(Message),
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
        /// Each variant belongs to just one channel and direction.
        #[derive(Debug,Eq,PartialEq)]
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

messages! {
    Allocate(agent::Control) => AgentUp, "route.allocate", true;
    Assigned(Assigned) => AgentDown, "route.assigned", true;
    Confirm(Proof) => AgentUp, "route.confirm", true;
    Ready(Route) => AgentDown, "route.ready", true;
    Refresh(Renew) => AgentUp, "route.refresh", true;
    Refreshed(Renewed) => AgentDown, "route.refreshed", true;
    Unavailable(Wait) => AgentDown, "route.unavailable", true;
    Release(Route) => AgentUp, "route.release", false;
    Revoked(Route) => AgentDown, "route.revoked", false;
    Redeem(Open) => RelayUp, "route.redeem", true;
    Granted(Granted) => RelayDown, "route.granted", true;
    Renew(Renew) => RelayUp, "route.renew", true;
    Renewed(Renewed) => RelayDown, "route.renewed", true;
    Denied(Route) => RelayDown, "route.denied", true;
    Lost(Route) => RelayUp, "route.lost", false;
    Stop(Route) => RelayDown, "route.stop", false;
    Open(Open) => StandbyUp, "standby.open", true;
    Accepted(Proof) => StandbyDown, "standby.accepted", true;
}

impl Body {
    /// The complete referenced allocation, if this operation has one.
    pub fn route(&self) -> Option<Route> {
        Some(match self {
            Self::Allocate(_) | Self::Unavailable(_) => return None,
            Self::Assigned(a) => a.route,
            Self::Confirm(p) | Self::Accepted(p) => p.route,
            Self::Ready(r)
            | Self::Revoked(r)
            | Self::Denied(r)
            | Self::Stop(r)
            | Self::Lost(r)
            | Self::Release(r) => *r,
            Self::Refresh(r) | Self::Renew(r) => r.route,
            Self::Refreshed(r) | Self::Renewed(r) => r.route,
            Self::Redeem(o) | Self::Open(o) => o.route,
            Self::Granted(g) => g.route,
        })
    }
    fn validate(&self) -> Result<(), Error> {
        if self.route().is_some_and(|r| r.route_epoch.get() == 0) {
            return Err(Error::Invalid);
        }
        let valid = match self {
            Self::Assigned(a) => a.valid(),
            Self::Granted(g) => g.ttl_ms <= LEASE_MS,
            Self::Refresh(r) | Self::Renew(r) => r.sequence.get() > 0,
            Self::Refreshed(r) | Self::Renewed(r) => r.sequence.get() > 0 && r.ttl_ms <= LEASE_MS,
            _ => true,
        };
        valid.then_some(()).ok_or(Error::Invalid)
    }
}

impl Message {
    /// Match correlation, direction and complete route, including the renewal
    /// sequence. A matching message still needs an authenticated live generation.
    pub fn is_reply_to(&self, request: &Self) -> bool {
        if self.request_id.is_none() || self.request_id != request.request_id {
            return false;
        }
        match (&self.body, &request.body) {
            (Body::Assigned(a), Body::Allocate(c)) => a.route.control == *c,
            (Body::Ready(r), Body::Confirm(p)) => *r == p.route,
            (Body::Unavailable(_), Body::Allocate(_) | Body::Confirm(_) | Body::Refresh(_)) => true,
            (Body::Granted(g), Body::Redeem(o)) => g.route == o.route,
            (Body::Denied(r), Body::Redeem(o)) => *r == o.route,
            (Body::Denied(r), Body::Renew(n)) => *r == n.route,
            (Body::Refreshed(a), Body::Refresh(n)) | (Body::Renewed(a), Body::Renew(n)) => {
                a.route == n.route && a.sequence == n.sequence
            }
            (Body::Accepted(p), Body::Open(o)) => p.route == o.route,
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

/// Explicit opt-in dispatcher for the existing authenticated Agent connection.
/// Parse the original envelope once for its exact type, then use one reader.
/// With routing disabled, continue to call the original Agent decoder directly.
pub fn decode_control(direction: Direction, raw: &[u8]) -> Result<ControlFrame, Error> {
    let f = frame(raw)?;
    let agent_direction = match direction {
        Direction::AgentUp => agent::Direction::ControlRequest,
        Direction::AgentDown => agent::Direction::ControlReply,
        _ => return Err(Error::Unexpected),
    };
    match f.kind.as_str() {
        "agent.register" | "agent.registered" | "agent.heartbeat" | "agent.received"
        | "agent.revoked" | "agent.error" => agent::decode(agent_direction, raw)
            .map(ControlFrame::Agent)
            .map_err(|_| Error::Invalid),
        _ => parsed(direction, &f).map(ControlFrame::Route),
    }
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
