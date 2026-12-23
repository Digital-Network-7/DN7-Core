//! Server-approved Agent standby, independent of terminal and file authority.
//!
//! An active route is only proof that both standby connections are live.
//! The protocol has no data frames, target address, tunnel or SSH permission.
//! The current operational profile accepts only a pinned loopback endpoint.

mod codec;
mod lease;
mod model;

pub use codec::{Body, ControlFrame, Direction, Error, Message, decode, decode_control, encode};
pub use lease::{Authority, Lease, StateError};
pub use model::*;
use std::num::NonZeroU32;

/// Route contract version, independent of other DN7 protocols.
pub const VERSION: u32 = 1;
/// Maximum complete text message. Also enforce during transport reassembly.
pub const MAX_BYTES: usize = 16 * 1024;
/// Dedicated mutually authenticated Relay to Server WebSocket.
pub const CONTROL_PATH: &str = "/relay/v1/routes";
/// Dedicated mutually authenticated Agent to Relay WebSocket.
pub const STANDBY_PATH: &str = "/agent/v1/standby";
/// Maximum lifetime of either leg between authenticated renewals.
pub const LEASE_MS: NonZeroU32 = match NonZeroU32::new(60_000) {
    Some(value) => value,
    None => unreachable!(),
};
/// Maximum time to redeem a new ticket or confirm the resulting challenge.
pub const TICKET_MS: NonZeroU32 = match NonZeroU32::new(10_000) {
    Some(value) => value,
    None => unreachable!(),
};
