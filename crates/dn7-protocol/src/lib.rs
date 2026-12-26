//! Shared protocol values used by DN7 applications.
//!
//! The error payload is independent of the versioned message envelope.
//! Use the same validated [types] when constructing or decoding fields.

pub mod agent;
mod error;
pub mod v1;

pub use dn7_types as types;
pub use error::{ErrorCode, ErrorPayload};

pub mod transfer;

pub mod route;

pub mod metering;

pub mod host_keys;

pub mod placement;

pub mod strict;

pub mod handshake;

pub mod network;

pub mod admission;
