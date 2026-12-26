//! Pure decisions shared between the DN7 control and data planes.
//!
//! Inputs must come from authenticated, current observations. These functions
//! neither grant access nor perform IO. Callers enforce persistence, leases,
//! account suspension and live authorization separately from entitlements.

#[cfg(feature = "accept")]
pub mod accept;
pub mod bandwidth;
pub mod binding;
#[cfg(feature = "identity")]
pub mod identity;
pub mod networks;
pub mod ssh;

/// A UTC day in whole seconds.
pub const DAY: u64 = 86_400;
/// Maximum version representable exactly by all DN7 clients.
pub const MAX_REVISION: u64 = 9_007_199_254_740_991;
/// Last whole second in year 9999.
pub const MAX_TIME: u64 = 253_402_300_799;

/// Shared validity and expiration arithmetic.
pub mod lifetime;
