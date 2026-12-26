//! Physical node ceilings. Both traffic directions debit the user's shared
//! rate. The provider's outbound-only byte counter is a separate quantity.

/// Priority turns for each independently scheduled class. A queue with no
/// eligible demand is skipped. Active accounts rotate within one priority.
pub const TURNS: [u8; 7] = [1, 2, 3, 1, 2, 1, 1];

/// The class comes from the authenticated service, never a client label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Shell interaction and other low-volume traffic.
    Interactive,
    /// Files, private networks and sustained heavy terminal traffic.
    Bulk,
}

/// A conservative split of a single resource. Rounding always leaves the
/// remainder with the host. Values can be bits/s, bytes, or burst bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pools {
    interactive: u64,
    bulk: u64,
    host: u64,
}
impl Pools {
    /// Split a node's physical capacity once, before splitting among processes.
    /// No class may borrow unused host or peer-class capacity.
    pub const fn split(total: u64) -> Self {
        let bulk = (total as u128 * 70 / 100) as u64;
        let interactive = total / 4;
        Self {
            bulk,
            interactive,
            host: total - bulk - interactive,
        }
    }
    /// Return the maximum amount for this class.
    pub const fn limit(self, class: Class) -> u64 {
        match class {
            Class::Interactive => self.interactive,
            Class::Bulk => self.bulk,
        }
    }
    /// Reserved for host operations. Never add this to forwarding credit.
    pub const fn host(self) -> u64 {
        self.host
    }
    /// Aggregate user ceiling after conservative integer rounding.
    pub const fn forwarding(self) -> u64 {
        self.interactive + self.bulk
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn operator_examples_use_decimal_mbps() {
        for (mbps, bulk, interactive, host) in [
            (200, 140_000_000, 50_000_000, 10_000_000),
            (30, 21_000_000, 7_500_000, 1_500_000),
        ] {
            let p = Pools::split(mbps * 1_000_000);
            assert_eq!(
                (p.limit(Class::Bulk), p.limit(Class::Interactive), p.host()),
                (bulk, interactive, host)
            );
        }
    }
    #[test]
    fn neither_rounding_nor_maximum_capacity_mint_credit() {
        for n in (0..=10_000).chain(u64::MAX - 100..=u64::MAX) {
            let p = Pools::split(n);
            assert_eq!(p.forwarding() + p.host(), n);
            assert!(u128::from(p.bulk) * 100 <= u128::from(n) * 70);
            assert!(u128::from(p.interactive) * 100 <= u128::from(n) * 25);
            assert!(u128::from(p.host) * 100 >= u128::from(n) * 5);
        }
    }
}
