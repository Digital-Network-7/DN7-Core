//! Validated values shared by DN7 applications.
//!
//! Parse wire values directly into their destination types. This preserves
//! validation of integer tokens and duplicate fields in the original JSON.
//!
//! ```
//! use dn7_types::{DeviceId, TerminalSize};
//!
//! let device: DeviceId = "9a3203a7-8420-4a98-a97b-812b41bd5d19".parse()?;
//! let size = TerminalSize::try_new(137, 43)?;
//! assert_eq!((size.cols(), size.rows()), (137, 43));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod ids;
#[cfg(feature = "schema")]
mod schema;
mod terminal;
mod text;
mod ticket;
mod timestamp;
mod units;

pub use ids::{
    AccountId, DeviceId, IdentityId, InvalidId, RelayId, RequestId, SessionId, SessionLeaseId,
};
pub use terminal::{InvalidTerminalSize, TerminalSize};
pub use ticket::{InvalidTicket, SessionTicket};
pub use timestamp::{InvalidTimestamp, UtcTimestamp};
pub use units::{
    BasisPoints, BitsPerSecond, ByteCount, ByteOffset, InvalidBasisPoints, InvalidCounter,
    Milliseconds, SequenceNumber,
};
