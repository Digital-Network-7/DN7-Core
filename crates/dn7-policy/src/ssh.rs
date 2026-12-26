//! Shared validation for an inventory SSH login and its managed binding.

/// Validate the exact login accepted for the inventory. The SSH transport
/// still applies its own 256-byte ceiling. Never trim or normalize a login.
pub fn valid_username(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.chars().count() <= 64
        && !value.chars().any(|c| {
            c.is_whitespace()
                || c.is_control()
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_names_count_scalars_with_a_separate_transport_ceiling() {
        for ch in ["A", "é", "漢", "𠮷"] {
            for n in [1, 22, 63, 64] {
                assert!(valid_username(&ch.repeat(n)));
            }
            assert!(!valid_username(&ch.repeat(65)));
        }
        assert!(valid_username(&"e\u{301}".repeat(32)));
        assert!(!valid_username(&"e\u{301}".repeat(33)));
        for name in [
            "",
            " a",
            "x y",
            "x\t",
            "x\n",
            "\u{85}",
            "x\u{a0}y",
            "a\0",
            "x\u{2002}",
            "x\u{3000}",
            "x\u{202e}y",
            "y\u{2069}",
        ] {
            assert!(!valid_username(name));
        }
    }
}
