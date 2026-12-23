//! Budget permissions and cumulative evidence on one authenticated Relay
//! control generation. Wire validity does not prove peer identity, permission,
//! durable settlement or the freshness of a grant.
mod codec;
mod model;
mod settlement;
pub use codec::{Body, Direction, Error, Message, decode, encode};
pub use model::*;
pub use settlement::{Change, Delta, SettlementError};

/// Version of the metering envelope.
pub const VERSION: u32 = 1;
/// Private mTLS WebSocket, independent of browser and route endpoints.
pub const CONTROL_PATH: &str = "/relay/v1/metering";
/// Maximum whole text message in UTF-8 bytes, also enforced per frame.
pub const MAX_BYTES: usize = 16 * 1024;
/// Maximum lease duration. The original clock starts at the request.
pub const MAX_LEASE_MS: u32 = 60_000;
