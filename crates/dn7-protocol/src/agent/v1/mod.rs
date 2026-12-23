//! Agent control protocol version 1. This is independent of terminal V1.
//!
//! Choose the direction from the authenticated transport, never from the
//! message. Decoding validates data only. Server verifies ownership, updates
//! the database atomically and binds credentials to the authenticated peer.

mod codec;
mod model;
mod state;

pub use codec::{Body, CodecError, Direction, Message, decode, encode};
pub use model::*;
pub use state::{Approval, BrowserContext, Presence, TransitionError};

/// Agent control major version.
pub const VERSION: u32 = 1;
/// Hard upper bound on a complete envelope. Enforce during reassembly too.
pub const MAX_BYTES: usize = 16 * 1024;
