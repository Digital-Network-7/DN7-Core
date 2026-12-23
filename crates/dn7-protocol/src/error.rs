use std::fmt;

use serde::de::{Error as _, MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer, Serialize};

// Keep the encoder and the string-only decoder on the same list of wire names.
macro_rules! error_codes {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        /// A machine-readable failure code for selecting localized client messages.
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
        #[non_exhaustive]
        pub enum ErrorCode {
            $(
                #[doc = $name]
                #[serde(rename = $name)]
                $variant,
            )+
            /// Receive-only generic failure. The unrecognized text is discarded.
            #[serde(skip_serializing)]
            Unknown,
        }

        impl<'de> Deserialize<'de> for ErrorCode {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct CodeVisitor;

                impl Visitor<'_> for CodeVisitor {
                    type Value = ErrorCode;

                    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                        f.write_str("an error code string")
                    }

                    fn visit_str<E: serde::de::Error>(self, code: &str) -> Result<ErrorCode, E> {
                        Ok(match code {
                            $($name => ErrorCode::$variant,)+
                            _ => ErrorCode::Unknown,
                        })
                    }
                }

                deserializer.deserialize_str(CodeVisitor)
                    .map_err(|_| D::Error::custom("expected an error code string"))
            }
        }
    };
}

error_codes! {
    ProtocolUnsupportedVersion => "protocol.unsupported_version",
    ProtocolUnknownType => "protocol.unknown_type",
    ProtocolInvalidState => "protocol.invalid_state",
    AuthInvalidGrant => "auth.invalid_grant",
    RelayUnavailable => "relay.unavailable",
    AgentRoutePending => "agent.route_pending",
    AgentRouteChanged => "agent.route_changed",
    AgentOffline => "agent.offline",
    SshHostKeyUnknown => "ssh.host_key_unknown",
    SshHostKeyChanged => "ssh.host_key_changed",
    SshAuthenticationFailed => "ssh.authentication_failed",
    TerminalSlowConsumer => "terminal.slow_consumer",
}

/// The body of an error message. It carries no diagnostic text or credentials.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[cfg_attr(
    feature = "schema",
    derive(schemars::JsonSchema),
    schemars(deny_unknown_fields)
)]
pub struct ErrorPayload {
    // Unknown string codes are accepted on input and mapped to a generic failure.
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    code: ErrorCode,
    fatal: bool,
    retryable: bool,
}

impl ErrorPayload {
    /// Unknown failures preserve the connection close flag and never permit retries.
    pub const fn new(code: ErrorCode, fatal: bool, retryable: bool) -> Self {
        Self {
            code,
            fatal,
            retryable: retryable && !matches!(code, ErrorCode::Unknown),
        }
    }

    /// Selects a client message, falling back to a generic failure for unknown codes.
    pub const fn code(&self) -> ErrorCode {
        self.code
    }

    /// Whether the current connection must end.
    pub const fn fatal(&self) -> bool {
        self.fatal
    }

    /// Whether an otherwise eligible operation may be initiated again.
    pub const fn retryable(&self) -> bool {
        self.retryable
    }
}

impl<'de> Deserialize<'de> for ErrorPayload {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct PayloadVisitor;

        impl<'de> Visitor<'de> for PayloadVisitor {
            type Value = ErrorPayload;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an error payload object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Fields {
                    code: ErrorCode,
                    fatal: bool,
                    retryable: bool,
                }

                let fields = Fields::deserialize(MapAccessDeserializer::new(map))?;
                Ok(ErrorPayload::new(
                    fields.code,
                    fields.fatal,
                    fields.retryable,
                ))
            }
        }

        // Reject positional arrays and keep untrusted keys and values out of diagnostics.
        deserializer
            .deserialize_map(PayloadVisitor)
            .map_err(|_| D::Error::custom("invalid error payload"))
    }
}
