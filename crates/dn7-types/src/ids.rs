use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;
use uuid::{Uuid, Variant, Version};

/// An identifier failed UUID validation or used a noncanonical spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("expected a non-nil UUIDv4 in lowercase hyphenated form")]
pub struct InvalidId;

fn validate_uuid(uuid: Uuid) -> Result<Uuid, InvalidId> {
    if uuid.is_nil()
        || uuid.get_version() != Some(Version::Random)
        || uuid.get_variant() != Variant::RFC4122
    {
        return Err(InvalidId);
    }
    Ok(uuid)
}

fn parse_id(text: &str) -> Result<Uuid, InvalidId> {
    let uuid = Uuid::parse_str(text).map_err(|_| InvalidId)?;
    // The UUID parser also accepts uppercase, compact, braced and URN forms.
    if uuid.hyphenated().encode_lower(&mut Uuid::encode_buffer()) != text {
        return Err(InvalidId);
    }
    validate_uuid(uuid)
}

macro_rules! define_id {
    ($(#[$attr:meta])* $name:ident) => {
        $(#[$attr])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name(Uuid);

        impl $name {
            /// Borrows the validated UUID.
            pub const fn as_uuid(&self) -> &Uuid {
                &self.0
            }
        }

        impl TryFrom<Uuid> for $name {
            type Error = InvalidId;

            fn try_from(uuid: Uuid) -> Result<Self, Self::Error> {
                validate_uuid(uuid).map(Self)
            }
        }

        impl FromStr for $name {
            type Err = InvalidId;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                parse_id(text).map(Self)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                crate::text::deserialize(deserializer, "a lowercase hyphenated UUIDv4 string")
            }
        }
    };
}

define_id!(
    /// The account that owns a shared quota.
    AccountId
);

define_id!(
    /// A saved target device. Its name or access mode may change.
    ///
    /// ```compile_fail,E0308
    /// use dn7_types::{DeviceId, IdentityId};
    ///
    /// fn select_device(_: DeviceId) {}
    /// fn connect(identity: IdentityId) {
    ///     select_device(identity);
    /// }
    /// ```
    DeviceId
);

define_id!(
    /// An SSH login identity, independent of the target device.
    IdentityId
);

define_id!(
    /// A managed relay node.
    RelayId
);

define_id!(
    /// A single terminal session.
    SessionId
);

define_id!(
    /// Correlates a control request with its response.
    RequestId
);

define_id!(
    /// A session grant that retains its identifier across renewals.
    SessionLeaseId
);
