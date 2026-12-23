use super::{MAX_BYTES, model::*, values::authority};
use dn7_types::RequestId;
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{DeserializeOwned, IntoDeserializer},
};
use serde_json::value::RawValue;
use thiserror::Error;

/// Wire validation failure. Never echoes a path, header, ticket or body.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub enum Error {
    /// Complete frame is too large.
    #[error("transfer message exceeds limit")]
    Oversize,
    /// Parse, shape, value or invariant violation.
    #[error("invalid transfer message")]
    Invalid,
    /// Version, direction, kind or correlation mismatch.
    #[error("unexpected transfer message")]
    Unexpected,
}
pub(super) fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
pub(super) fn string_enum<'de, T: DeserializeOwned, D: Deserializer<'de>>(
    d: D,
) -> Result<T, D::Error> {
    T::deserialize(String::deserialize(d)?.into_deserializer())
}
fn check(valid: bool) -> Result<(), Error> {
    valid.then_some(()).ok_or(Error::Invalid)
}
fn object<'a, T: Deserialize<'a>>(raw: &'a [u8]) -> Result<T, Error> {
    if raw.len() > MAX_BYTES {
        return Err(Error::Oversize);
    }
    check(raw.trim_ascii_start().starts_with(b"{"))?;
    serde_json::from_slice(raw).map_err(|_| Error::Invalid)
}
fn bytes<T: Serialize>(value: &T) -> Result<Vec<u8>, Error> {
    let output = serde_json::to_vec(value).map_err(|_| Error::Invalid)?;
    if output.len() > MAX_BYTES {
        return Err(Error::Oversize);
    }
    Ok(output)
}
mod sealed {
    pub trait Check {
        fn validate(&self) -> Result<(), super::Error>;
    }
}
use sealed::Check;
/// A typed HTTP body. Its endpoint chooses the type before inspecting bytes.
pub trait Wire: Serialize + DeserializeOwned + Check {
    /// Maximum complete HTTP body size for this endpoint.
    const LIMIT: usize = MAX_BYTES;
}
impl Wire for Create {}
impl Wire for Issued {}
impl Wire for Status {}
impl Wire for Listing {
    const LIMIT: usize = super::MAX_LIST_BYTES;
}

/// Decode original HTTP body bytes, preserving token types and duplicate names.
pub fn decode<T: Wire>(raw: &[u8]) -> Result<T, Error> {
    if raw.len() > T::LIMIT {
        return Err(Error::Oversize);
    }
    check(raw.trim_ascii_start().starts_with(b"{"))?;
    let value: T = serde_json::from_slice(raw).map_err(|_| Error::Invalid)?;
    value.validate()?;
    Ok(value)
}
/// Validate before sending. Encoded assignments include secrets.
pub fn encode<T: Wire>(value: &T) -> Result<Vec<u8>, Error> {
    value.validate()?;
    let output = serde_json::to_vec(value).map_err(|_| Error::Invalid)?;
    if output.len() > T::LIMIT {
        return Err(Error::Oversize);
    }
    Ok(output)
}

impl Check for Create {
    fn validate(&self) -> Result<(), Error> {
        check(
            self.path.permits(self.operation)
                && self.upload_bytes.is_some() == (self.operation == Operation::Upload),
        )
    }
}
impl Check for Issued {
    fn validate(&self) -> Result<(), Error> {
        let route = self.operation.route(self.transfer_id);
        check(
            self.relay_url
                .strip_prefix("https://")
                .and_then(|s| s.strip_suffix(&route))
                .is_some_and(authority),
        )
    }
}
impl Check for Status {
    fn validate(&self) -> Result<(), Error> {
        let is_upload = self.operation == Operation::Upload;
        let minimum = match self.phase {
            Phase::Committing | Phase::Uncertain => 2,
            Phase::Succeeded if is_upload => 3,
            Phase::Succeeded => 2,
            Phase::Streaming => 1,
            _ => 0,
        };
        check(self.sequence.get() >= minimum)?;
        check(self.sequence.get() > 1 || self.confirmed_bytes.get() == 0)?;
        if self.sequence.get() == 1 && self.phase == Phase::Streaming {
            check(self.confirmed_bytes.get() == 0 && !self.cleanup_pending)?;
        }
        check(
            (self.operation != Operation::List || self.confirmed_bytes.get() == 0)
                && (is_upload
                    || (!self.cleanup_pending
                        && !matches!(self.phase, Phase::Committing | Phase::Uncertain)))
                && (self.phase != Phase::Pending
                    || (self.sequence.get() == 0
                        && self.confirmed_bytes.get() == 0
                        && !self.cleanup_pending))
                && (self.sequence.get() > 0
                    || (matches!(
                        self.phase,
                        Phase::Pending | Phase::Cancelled | Phase::Failed
                    ) && self.confirmed_bytes.get() == 0
                        && !self.cleanup_pending)),
        )
    }
}
impl Check for Grant {
    fn validate(&self) -> Result<(), Error> {
        fn token(s: &str) -> bool {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
                && !matches!(s, "." | "..")
        }
        check(
            self.device_version.get() > 0
                && self.identity_version.get() > 0
                && self.path.permits(self.operation)
                && (self.operation != Operation::List || self.max_bytes.get() == 0)
                && token(&self.budget_ref)
                && token(&self.root_ref),
        )
    }
}
impl Check for Report {
    fn validate(&self) -> Result<(), Error> {
        check(self.sequence.get() > 0 && self.phase != Phase::Pending)
    }
}
macro_rules! simple {
    ($($t:ty),+) => {$(impl Check for $t {
        fn validate(&self)->Result<(),Error>{Ok(())}
    })+}
}
simple!(Redeem, Lease, Denied);
impl Check for Renew {
    fn validate(&self) -> Result<(), Error> {
        check(self.renewal_sequence.get() > 0)
    }
}
impl Check for Renewed {
    fn validate(&self) -> Result<(), Error> {
        check(self.renewal_sequence.get() > 0)
    }
}

/// Derived from the authenticated transport role, never the JSON payload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    /// Relay to Server.
    Up,
    /// Server to Relay.
    Down,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    v: u32,
    #[serde(rename = "type")]
    kind: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    request_id: Option<RequestId>,
    payload: T,
}
macro_rules! messages {
    ($($variant:ident($t:ty) => $role:ident,$name:literal,$id:literal;)+)=>{
        /// Role-specific transfer control payloads.
        #[derive(Debug)]
        pub enum Body{
            $(#[doc=concat!("Payload of ",$name,".")] $variant($t),)+
        }

        /// Validate the envelope, role, request correlation and strict payload.
        pub fn decode_control(direction:Direction,raw:&[u8])->Result<Message,Error>{
            let outer:Envelope<&RawValue>=object(raw)?;
            if outer.v!=1{return Err(Error::Unexpected)}
            let request_id=outer.request_id;
            let body=match (direction,outer.kind.as_str(),request_id.is_some()){
                $((Direction::$role,$name,$id)=>{
                    let value:$t=object(outer.payload.get().as_bytes())?;
                    value.validate()?;
                    Body::$variant(value)
                },)+
                _=>return Err(Error::Unexpected)
            };
            Ok(Message{request_id,body})
        }

        /// Serialize only an operation permitted in this control direction.
        pub fn encode_control(direction:Direction,msg:&Message)->Result<Vec<u8>,Error>{
            match (direction,&msg.body,msg.request_id.is_some()){
                $((Direction::$role,Body::$variant(value),$id)=>{
                    value.validate()?;
                    bytes(&Envelope{v:1,kind:$name.to_owned(),request_id:msg.request_id,payload:value})
                },)+
                _=>Err(Error::Unexpected)
            }
        }
    }
}
messages! {
    Redeem(Redeem)=>Up,"transfer.redeem",true;
    Granted(Grant)=>Down,"transfer.granted",true;
    Report(Report)=>Up,"transfer.report",true;
    Recorded(Report)=>Down,"transfer.recorded",true;
    Renew(Renew)=>Up,"transfer.renew",true;
    Renewed(Renewed)=>Down,"transfer.renewed",true;
    Revoked(Lease)=>Down,"transfer.revoked",false;
    Denied(Denied)=>Down,"transfer.denied",true;
}

impl Message {
    /// Verify a reply against the request stored on the authenticated
    /// connection. The transport must still check generation and deadline.
    pub fn is_reply_to(&self, request: &Self) -> bool {
        if self.request_id.is_none() || self.request_id != request.request_id {
            return false;
        }
        match (&self.body, &request.body) {
            (Body::Granted(a), Body::Redeem(r)) => {
                a.transfer_id == r.transfer_id && a.operation == r.operation
            }
            (Body::Recorded(a), Body::Report(r)) => a == r,
            (Body::Renewed(a), Body::Renew(r)) => {
                a.transfer_id == r.transfer_id
                    && a.lease_id == r.lease_id
                    && a.renewal_sequence == r.renewal_sequence
            }
            (Body::Denied(d), Body::Redeem(r)) => d.transfer_id == r.transfer_id,
            (Body::Denied(d), Body::Report(r)) => d.transfer_id == r.transfer_id,
            (Body::Denied(d), Body::Renew(r)) => d.transfer_id == r.transfer_id,
            _ => false,
        }
    }
}

pub(super) fn check_grant(grant: &Grant) -> Result<(), Error> {
    grant.validate()
}

pub(super) fn entries<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Entry>, D::Error> {
    use serde::de::{Error as _, SeqAccess, Visitor};
    struct Entries;
    impl<'de> Visitor<'de> for Entries {
        type Value = Vec<Entry>;
        fn expecting(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            fmt.write_str("bounded transfer directory listing")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut entries = Vec::new();
            while let Some(raw) = seq.next_element::<&RawValue>()? {
                if entries.len() >= super::MAX_ENTRIES {
                    return Err(A::Error::custom("too many entries"));
                }
                entries.push(object(raw.get().as_bytes()).map_err(A::Error::custom)?);
            }
            Ok(entries)
        }
    }
    d.deserialize_seq(Entries)
}
impl Check for Listing {
    fn validate(&self) -> Result<(), Error> {
        check(self.entries.len() <= super::MAX_ENTRIES)?;
        let mut names = std::collections::HashSet::new();
        check(self.entries.iter().all(|e| {
            e.name.parts().count() == 1
                && names.insert(e.name.as_str())
                && (e.kind == EntryKind::File) == e.bytes.is_some()
        }))
    }
}
