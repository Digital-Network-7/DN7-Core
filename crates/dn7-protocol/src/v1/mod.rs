//! Version 1 of the terminal and Relay control protocol.
//!
//! Pass one complete text message to a role-specific decoder. The transport
//! must also bound reassembly. Binary PTY data uses [terminal::validate_chunk].

mod codec;
pub mod control;
pub mod exchange;
pub mod flow;
pub mod http;
pub mod lease;
pub mod session;
pub mod terminal;

use crate::ErrorPayload;
use dn7_types::RequestId;
use serde::{Deserialize, Serialize};

pub use codec::CodecError;

/// Maximum encoded size of one JSON message or session HTTP body.
pub const MAX_JSON_BYTES: usize = 16 * 1024;
/// Maximum size of a reassembled PTY message.
pub const MAX_BINARY_BYTES: usize = 32 * 1024;
/// Maximum outstanding PTY output per connection.
pub const OUTPUT_WINDOW_BYTES: u32 = 256 * 1024;
/// Maximum queued input per connection.
pub const INPUT_QUEUE_BYTES: usize = 64 * 1024;

/// A request or its reply, scoped to one exchange on one link.
#[derive(Debug, PartialEq, Eq)]
pub struct Correlated<T> {
    /// Echoed by the peer when replying.
    pub request_id: RequestId,
    /// A typed payload appropriate for the direction of travel.
    pub payload: T,
}

/// A protocol failure, optionally associated with a request.
#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    /// Absent for a failure outside a request.
    pub request_id: Option<RequestId>,
    /// Machine-readable failure without internal diagnostics.
    pub payload: ErrorPayload,
}

/// Machine-readable close and revocation reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The user closed the terminal.
    User,
    /// The service revoked access.
    Revoked,
    /// The remote process exited.
    Exit,
    /// An application deadline expired.
    Timeout,
    /// A required connection was lost.
    Disconnected,
    /// An otherwise unspecified failure.
    Error,
}

/// The only grant purpose supported by this terminal API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// An interactive terminal.
    Terminal,
}
