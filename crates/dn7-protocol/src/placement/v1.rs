//! Opt-in extension on the registered Agent mTLS connection.
//!
//! Only the Server supplies time and assignment data. This protocol contains
//! no endpoints, credentials, forwarding permission or arbitrary commands.

use crate::agent::v1::Control;
use dn7_policy::{MAX_TIME, binding::Binding};
use dn7_types::RequestId;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use thiserror::Error;

/// Bound the complete placement frame before parsing a payload.
pub const MAX_BYTES: usize = 2048;
/// Version of this extension, independent of route V1.
pub const VERSION: u32 = 1;

const QUERY: &str = "placement.read";
const SNAPSHOT: &str = "placement.state";

/// The caller determines direction from the registered socket.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    /// Device requesting an authenticated schedule.
    AgentUp,
    /// Server returning the current device decision.
    AgentDown,
}

/// Peer-supplied bytes are never included in an error.
#[derive(Debug, Clone, Copy, Error, Eq, PartialEq)]
pub enum Error {
    /// Too large or malformed, including positional objects and duplicated fields.
    #[error("invalid placement envelope")]
    Invalid,
    /// Wrong direction, version, message type or device.
    #[error("unexpected placement message")]
    Unexpected,
}

/// Authoritative snapshot for one registered control incarnation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct State {
    /// Must exactly match the authenticated request.
    pub control: Control,
    /// UTC milliseconds observed by Server during this request.
    pub observed_ms: u64,
    /// Unavailable is an explicit null. It cannot grant access or erase a
    /// client's highest previously accepted revision.
    #[serde(deserialize_with = "Option::deserialize")]
    pub binding: Option<Binding>,
}
impl State {
    fn check(&self) -> Result<(), Error> {
        if self.observed_ms < 1000 || self.observed_ms / 1000 > MAX_TIME {
            return Err(Error::Invalid);
        }
        if let Some(binding) = self.binding {
            binding
                .check(self.control.binding.device_id, None)
                .map_err(|_| Error::Unexpected)?;
        }
        Ok(())
    }
}

/// The two operations have distinct directions and are always correlated.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Body {
    /// Agent asks for its own schedule.
    Read(Control),
    /// Response to one read.
    State(State),
}

/// One complete placement frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Message {
    /// A fresh ID scoped to this control connection. Never reuse it.
    pub request_id: RequestId,
    /// A request or a complete snapshot.
    pub body: Body,
}
impl Message {
    /// Both the operation and the exact live connection must match. Checking
    /// deadlines, consuming the pending request and validating any previous
    /// version remain the responsibility of the receiving owner.
    pub fn answers(&self, query: &Self) -> bool {
        self.request_id == query.request_id
            && matches!((self.body,query.body),(Body::State(s),Body::Read(c)) if c==s.control)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame<T> {
    v: u32,
    #[serde(rename = "type")]
    kind: String,
    request_id: RequestId,
    payload: T,
}

/// Decode the original bytes. No value tree is used to normalize duplicate
/// fields or numeric spellings. No valid placement payload contains an array.
pub fn decode(direction: Direction, raw: &[u8]) -> Result<Message, Error> {
    if raw.len() > MAX_BYTES || raw.contains(&b'[') {
        return Err(Error::Invalid);
    }
    let frame: Frame<&RawValue> = serde_json::from_slice(raw).map_err(|_| Error::Invalid)?;
    if frame.v != VERSION {
        return Err(Error::Unexpected);
    }
    let body = match (direction, frame.kind.as_str()) {
        (Direction::AgentUp, QUERY) => {
            Body::Read(serde_json::from_str(frame.payload.get()).map_err(|_| Error::Invalid)?)
        }
        (Direction::AgentDown, SNAPSHOT) => {
            let state: State =
                serde_json::from_str(frame.payload.get()).map_err(|_| Error::Invalid)?;
            state.check()?;
            Body::State(state)
        }
        _ => return Err(Error::Unexpected),
    };
    Ok(Message {
        request_id: frame.request_id,
        body,
    })
}

/// Classify an optional extension without modifying a legacy frame. Any
/// claimed placement frame must pass strict validation. Other bytes still
/// **must** go through their original Agent or route decoder.
pub fn on_control(direction: Direction, raw: &[u8]) -> Result<Option<Message>, Error> {
    if raw.len() > crate::agent::v1::MAX_BYTES {
        return Err(Error::Invalid);
    }
    #[derive(Deserialize)]
    struct Tag {
        #[serde(rename = "type")]
        kind: String,
    }
    let tag: Tag = serde_json::from_slice(raw).map_err(|_| Error::Invalid)?;
    if tag.kind.starts_with("placement.") {
        decode(direction, raw).map(Some)
    } else {
        Ok(None)
    }
}

/// Encode only valid directional messages.
pub fn encode(direction: Direction, msg: &Message) -> Result<Vec<u8>, Error> {
    let bytes = match (direction, msg.body) {
        (Direction::AgentUp, Body::Read(control)) => serde_json::to_vec(&Frame {
            v: VERSION,
            kind: QUERY.to_owned(),
            request_id: msg.request_id,
            payload: control,
        }),
        (Direction::AgentDown, Body::State(state)) => {
            state.check()?;
            serde_json::to_vec(&Frame {
                v: VERSION,
                kind: SNAPSHOT.to_owned(),
                request_id: msg.request_id,
                payload: state,
            })
        }
        _ => return Err(Error::Unexpected),
    }
    .map_err(|_| Error::Invalid)?;
    if bytes.len() > MAX_BYTES {
        return Err(Error::Invalid);
    }
    Ok(bytes)
}
