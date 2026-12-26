//! Structural checks for a single provisioning certificate. Trust anchors,
//! pinning, name verification, signature checks and live TLS authentication
//! belong to each application. An approved role alone never authenticates a peer.

use x509_parser::{extensions::ExtendedKeyUsage, prelude::X509Certificate};

/// Required purpose in one locally provisioned trust domain.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// An issuing authority. Its authorization is configured independently.
    Root,
    /// A leaf issued exclusively for TLS client authentication.
    Client,
    /// A leaf issued exclusively for TLS server authentication.
    Server,
}

/// Read exactly one complete DER certificate. Never ignore a trailing object.
pub fn parse(der: &[u8]) -> Option<X509Certificate<'_>> {
    let (rest, cert) = x509_parser::parse_x509_certificate(der).ok()?;
    rest.is_empty().then_some(cert)
}

/// Match one and only one locally expected common name. This provisioning
/// label is separate from SAN matching and never replaces WebPKI checks.
pub fn has_label(cert: &X509Certificate<'_>, expected: &str) -> bool {
    let mut names = cert.subject().iter_common_name();
    names.next().and_then(|value| value.as_str().ok()) == Some(expected) && names.next().is_none()
}

/// Check the CA bit or the exclusive leaf purpose. Missing, repeated,
/// malformed, mixed or unrecognized leaf usage is rejected.
pub fn has_role(cert: &X509Certificate<'_>, role: Role) -> bool {
    if role == Role::Root {
        return cert.is_ca();
    }
    !cert.is_ca()
        && matches!(cert.extended_key_usage(), Ok(Some(ext)) if exclusive(ext.value, role))
}

fn exclusive(usage: &ExtendedKeyUsage<'_>, role: Role) -> bool {
    !usage.any
        && !usage.code_signing
        && !usage.email_protection
        && !usage.time_stamping
        && !usage.ocsp_signing
        && usage.other.is_empty()
        && matches!(
            (role, usage.server_auth, usage.client_auth),
            (Role::Server, true, false) | (Role::Client, false, true)
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_known_usage_combination_must_be_exclusive() {
        for bits in 0..128 {
            let enabled = |mask| bits & mask != 0;
            let usage = ExtendedKeyUsage {
                server_auth: enabled(1),
                client_auth: enabled(2),
                any: enabled(4),
                code_signing: enabled(8),
                email_protection: enabled(16),
                time_stamping: enabled(32),
                ocsp_signing: enabled(64),
                other: vec![],
            };
            assert_eq!(exclusive(&usage, Role::Server), bits == 1);
            assert_eq!(exclusive(&usage, Role::Client), bits == 2);
            assert!(!exclusive(&usage, Role::Root));
        }
        assert!(parse(b"").is_none());
        assert!(parse(&[0x30, 0, 0]).is_none());
    }
}
