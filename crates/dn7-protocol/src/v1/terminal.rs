//! Messages exchanged between a client and the assigned Relay.

use std::num::NonZeroU32;

use dn7_types::{ByteCount, SessionId, SessionTicket, TerminalSize};
use serde::{Deserialize, Serialize};

use super::{
    CodecError, Correlated, Failure, MAX_BINARY_BYTES, OUTPUT_WINDOW_BYTES, Reason, codec, kind,
};

/// First client message on a new terminal connection.
#[derive(Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Attach {
    /// Session assigned by the Server.
    pub session_id: SessionId,
    /// Single-use value sent only on this connection and its redemption.
    pub ticket: SessionTicket,
}

/// Cumulative count of PTY output the client has consumed.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Ack {
    /// Total bytes since this session became ready.
    pub consumed_bytes: ByteCount,
}

/// A request to release this terminal.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Close {
    /// Reason supplied by the client.
    #[serde(deserialize_with = "codec::string_enum")]
    pub reason: Reason,
}

/// Output may begin only after this reply to the initial attach.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
pub struct Ready {
    /// The attached session.
    pub session_id: SessionId,
    /// Initial dimensions, flattened as cols and rows. TerminalSize rejects
    /// any remaining field outside this pair.
    #[serde(flatten)]
    pub terminal: TerminalSize,
    /// Initial flow-control budget.
    #[cfg_attr(feature = "schema", schemars(extend("const" = OUTPUT_WINDOW_BYTES)))]
    pub output_window_bytes: NonZeroU32,
}

impl Ready {
    fn check(&self) -> Result<(), CodecError> {
        if self.output_window_bytes.get() != OUTPUT_WINDOW_BYTES {
            return Err(CodecError::InvalidMessage);
        }
        Ok(())
    }
}

/// Final notification from the Relay.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Closed {
    /// Why forwarding ended.
    #[serde(deserialize_with = "codec::string_enum")]
    pub reason: Reason,
    /// Exit status if the remote process supplied one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "codec::present"
    )]
    #[cfg_attr(feature = "schema", schemars(with = "u32", range(max = u32::MAX)))]
    pub exit_code: Option<u32>,
}

/// Text messages sent by a terminal client.
#[derive(Debug)]
pub enum ClientMessage {
    /// Present the ticket.
    Attach(Correlated<Attach>),
    /// Replace the current terminal dimensions.
    Resize(TerminalSize),
    /// Update the cumulative output receipt.
    Ack(Ack),
    /// Close the terminal.
    Close(Close),
}

/// Text messages sent to the terminal client.
#[derive(Debug, PartialEq, Eq)]
pub enum RelayMessage {
    /// The PTY is open and the Server has accepted the ready transition.
    Ready(Correlated<Ready>),
    /// The connection is finished.
    Closed(Closed),
    /// Failure during attach or a later operation.
    Error(Failure),
}

/// Decode one complete client message, preserving the original JSON tokens.
pub fn decode_client(bytes: &[u8]) -> Result<ClientMessage, CodecError> {
    let f = codec::Frame::parse(bytes)?;
    match f.kind.as_str() {
        kind::SESSION_ATTACH => Ok(ClientMessage::Attach(f.correlated()?)),
        kind::TERMINAL_RESIZE => Ok(ClientMessage::Resize(f.event()?)),
        kind::TERMINAL_ACK => Ok(ClientMessage::Ack(f.event()?)),
        kind::SESSION_CLOSE => Ok(ClientMessage::Close(f.event()?)),
        _ => Err(CodecError::UnexpectedType),
    }
}

/// Encode a client message without transport framing.
pub fn encode_client(msg: &ClientMessage) -> Result<Vec<u8>, CodecError> {
    match msg {
        ClientMessage::Attach(v) => codec::correlated(kind::SESSION_ATTACH, v),
        ClientMessage::Resize(v) => codec::event(kind::TERMINAL_RESIZE, v),
        ClientMessage::Ack(v) => codec::event(kind::TERMINAL_ACK, v),
        ClientMessage::Close(v) => codec::event(kind::SESSION_CLOSE, v),
    }
}

/// Decode a Relay response or event. Request matching is connection-specific.
pub fn decode_relay(bytes: &[u8]) -> Result<RelayMessage, CodecError> {
    let f = codec::Frame::parse(bytes)?;
    match f.kind.as_str() {
        kind::SESSION_READY => {
            let ready = f.correlated::<Ready>()?;
            ready.payload.check()?;
            Ok(RelayMessage::Ready(ready))
        }
        kind::SESSION_CLOSED => Ok(RelayMessage::Closed(f.event()?)),
        kind::ERROR => Ok(RelayMessage::Error(f.failure()?)),
        _ => Err(CodecError::UnexpectedType),
    }
}

/// Encode a Relay response or event.
pub fn encode_relay(msg: &RelayMessage) -> Result<Vec<u8>, CodecError> {
    match msg {
        RelayMessage::Ready(v) => {
            v.payload.check()?;
            codec::correlated(kind::SESSION_READY, v)
        }
        RelayMessage::Closed(v) => codec::event(kind::SESSION_CLOSED, v),
        RelayMessage::Error(v) => codec::failure(v),
    }
}

/// Validate the size without copying, decoding UTF-8 or interpreting control bytes.
pub fn validate_chunk(bytes: &[u8]) -> Result<&[u8], CodecError> {
    if bytes.len() > MAX_BINARY_BYTES {
        return Err(CodecError::TooLarge);
    }
    Ok(bytes)
}
