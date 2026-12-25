// SPDX-License-Identifier: GPL-3.0-or-later

//! Generation counters — the defence against handle reuse (the ABA problem).

/// A counter that distinguishes successive occupants of one table slot, and
/// successive incarnations of one object.
///
/// A [`Handle`](crate::Handle) records the generation its slot held when the
/// handle was minted; resolving the handle checks that generation still matches.
/// Closing a capability and reusing its slot, or destroying an object, bumps the
/// generation — so a stale handle fails closed rather than resolving to whatever
/// now occupies the slot. This is the mechanism behind RFC-0003 O-1
/// (unforgeability against reuse) and the destruction half of O-3 (revocation by
/// making outstanding capabilities inert).
///
/// Object generations use all 64 bits. Only slot generations cross the ABI,
/// so the table retires a slot after [`MAX_SLOT_GENERATION`](crate::MAX_SLOT_GENERATION)
/// to keep its generation within the handle word's 44 bits (RFC-0007 §6).
/// Neither counter may wrap back to a value a stale reference could match.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub struct Generation(u64);

impl Generation {
    /// The generation of a freshly created slot or object. Zero is reserved
    /// so the null handle can never name a live slot.
    pub const FIRST: Self = Self(1);

    /// Decode a generation without admitting the reserved value zero.
    #[must_use]
    pub(crate) const fn from_raw(value: u64) -> Option<Self> {
        if value == 0 { None } else { Some(Self(value)) }
    }

    /// The next generation, or [`None`] on 64-bit exhaustion. The table
    /// enforces the narrower limit for slots separately.
    #[must_use]
    pub const fn next(self) -> Option<Self> {
        match self.0.checked_add(1) {
            Some(n) => Some(Self(n)),
            None => None,
        }
    }

    /// The raw value, for packing into a handle or comparing on resolve.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "invalid fixtures must fail the test")]
mod tests {
    use super::Generation;

    #[test]
    fn first_is_one_and_advances() {
        assert_eq!(Generation::FIRST.get(), 1);
        assert_eq!(Generation::FIRST.next(), Some(Generation(2)));
        assert_eq!(Generation(2).next(), Some(Generation(3)));
    }

    #[test]
    fn generations_are_strictly_increasing_and_distinct() {
        let mut g = Generation::FIRST;
        let mut previous = None;
        for _ in 0..1000 {
            if let Some(p) = previous {
                assert!(g > p);
            }
            previous = Some(g);
            g = g.next().expect("u64 does not exhaust in 1000 steps");
        }
    }

    #[test]
    fn exhaustion_fails_closed_rather_than_wrapping() {
        // The whole point: at the boundary, `next` returns None instead of
        // wrapping to a value a stale handle could match.
        assert_eq!(Generation(u64::MAX).next(), None);
        // And one before the boundary still advances.
        assert_eq!(Generation(u64::MAX - 1).next(), Some(Generation(u64::MAX)));
    }
}
