//! Version 1 of the DN7 transfer protocol. No terminal ticket, PTY or
//! interactive session is involved. Enforce the transport limits before
//! allocation, and decode the original JSON bytes using [decode].
mod codec;
mod lease;
mod model;
mod state;
mod values;

pub use codec::{Body, Direction, Error, Wire, decode, decode_control, encode, encode_control};
pub use lease::{AuthorityLease, LeaseError, RelayLease};
pub use model::*;
pub use state::{Interruption, Machine, Outcome, TransitionError};
pub use values::{LeaseId, Path, Ticket, TransferId};

/// Maximum bytes for one control or HTTP message, excluding file content.
pub const MAX_BYTES: usize = 16 * 1024;
/// One logical chunk. An SSH adapter may further split it.
pub const BLOCK_BYTES: usize = 64 * 1024;
/// Dedicated transfer control channel, authenticated independently of users.
pub const CONTROL_PATH: &str = "/relay/v1/transfers";

/// Upper bound for an entire directory response. Never silently truncate.
pub const MAX_LIST_BYTES: usize = 256 * 1024;
/// Maximum direct entries returned by one authorized listing.
pub const MAX_ENTRIES: usize = 1024;
