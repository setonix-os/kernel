// SPDX-License-Identifier: GPL-3.0-or-later

//! Handles — the userspace-facing name for a capability.

use crate::Generation;

const INDEX_BITS: u32 = 20;
const INDEX_MASK: u64 = (1 << INDEX_BITS) - 1;

/// Number of slots addressable by the handle word's 20-bit index (RFC-0007 §6).
pub const MAX_TABLE_SLOTS: usize = 1 << INDEX_BITS;

/// Last generation a slot can use before it retires. The upper 44 bits of
/// the handle word hold this counter. Object generations remain 64 bits wide.
pub const MAX_SLOT_GENERATION: Generation =
    Generation::from_raw(u64::MAX >> INDEX_BITS).expect("the generation field is non-empty");

/// The value a process holds to name one of its own capabilities: an index into
/// its capability table, plus the [`Generation`] the slot held when the handle
/// was minted.
///
/// A handle carries no authority by itself and is meaningless outside the
/// process that holds it — it is a lookup key the kernel resolves against a table
/// only the kernel can write (RFC-0003 §3). Two things make it safe to hand to
/// userspace: the capability it names lives in kernel memory, so there is
/// nothing to forge; and the generation makes a stale handle fail closed instead
/// of aliasing a reused slot. Slot `7` in one process and slot `7` in another
/// name unrelated capabilities, or none.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Handle {
    index: u32,
    generation: Generation,
}

impl Handle {
    /// Constructs a handle naming slot `index` at `generation`. This accepts
    /// the full in-kernel widths. [`Self::to_word`] checks that both fields
    /// fit the ABI.
    #[must_use]
    pub const fn new(index: u32, generation: Generation) -> Self {
        Self { index, generation }
    }

    /// The table slot this handle names.
    #[must_use]
    pub const fn index(self) -> u32 {
        self.index
    }

    /// The generation this handle was minted at.
    #[must_use]
    pub const fn generation(self) -> Generation {
        self.generation
    }

    /// Pack the index into the low 20 bits and the slot generation into the
    /// high 44 bits (RFC-0007 §6). Returns [`None`] if either field would
    /// overflow. Truncation could name a different capability.
    #[must_use]
    pub fn to_word(self) -> Option<u64> {
        let index = u64::from(self.index);
        if index > INDEX_MASK || self.generation > MAX_SLOT_GENERATION {
            return None;
        }
        // Each generation owns a consecutive block of MAX_TABLE_SLOTS
        // words. The two bounds above keep the offset inside that block.
        let base = self.generation.get() << INDEX_BITS;
        Some(base + index)
    }

    /// Decode a handle word. The null word and every other word with a zero
    /// generation return [`None`]. The kernel must still resolve the handle
    /// against the calling process's table before exercising any authority.
    #[must_use]
    pub fn from_word(word: u64) -> Option<Self> {
        let generation = Generation::from_raw(word >> INDEX_BITS)?;
        let index = u32::try_from(word & INDEX_MASK).ok()?;
        Some(Self::new(index, generation))
    }
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "invalid fixtures must fail the test")]
mod tests {
    use super::{Handle, MAX_SLOT_GENERATION, MAX_TABLE_SLOTS};
    use crate::Generation;

    #[test]
    fn round_trips_index_and_generation() {
        let h = Handle::new(7, Generation::FIRST);
        assert_eq!(h.index(), 7);
        assert_eq!(h.generation(), Generation::FIRST);
    }

    #[test]
    fn handle_words_round_trip_with_the_index_in_the_low_twenty_bits() {
        assert_eq!(MAX_TABLE_SLOTS, 1 << 20);
        assert_eq!(MAX_SLOT_GENERATION.get(), (1 << 44) - 1);
        let mixed = Generation::from_raw(0xfed_cba9_8765).expect("non-zero generation");
        for (index, generation, word) in [
            (0, Generation::FIRST, 1 << 20),
            (0x4_3210, mixed, 0xfedc_ba98_7654_3210),
            ((1 << 20) - 1, MAX_SLOT_GENERATION, u64::MAX),
        ] {
            let handle = Handle::new(index, generation);
            assert_eq!(handle.to_word(), Some(word));
            assert_eq!(Handle::from_word(word), Some(handle));
        }
    }

    #[test]
    fn adjacent_generations_have_consecutive_word_ranges() {
        let last = Handle::new(0x000f_ffff, Generation::FIRST);
        let next = Generation::FIRST.next().expect("second generation");
        assert_eq!(last.to_word(), Some(0x001f_ffff));
        assert_eq!(Handle::new(0, next).to_word(), Some(0x0020_0000));
        assert_eq!(Handle::from_word(0x0020_0001), Some(Handle::new(1, next)));
    }

    #[test]
    fn every_zero_generation_word_is_invalid_including_null() {
        for word in 0..(1 << 20) {
            assert_eq!(Handle::from_word(word), None);
        }
    }

    #[test]
    fn neither_field_can_overflow_into_a_different_handle() {
        for index in [1 << 20, u32::MAX] {
            assert_eq!(Handle::new(index, Generation::FIRST).to_word(), None);
        }
        let beyond = MAX_SLOT_GENERATION
            .next()
            .expect("object generations continue");
        assert_eq!(Handle::new(0, beyond).to_word(), None);
        let last = Generation::from_raw(u64::MAX).expect("non-zero generation");
        assert_eq!(Handle::new(7, last).to_word(), None);
    }

    #[test]
    fn handles_differing_in_generation_are_distinct() {
        let g2 = Generation::FIRST.next().expect("second generation exists");
        assert_ne!(Handle::new(7, Generation::FIRST), Handle::new(7, g2));
        // Same slot, same generation: equal.
        assert_eq!(Handle::new(7, g2), Handle::new(7, g2));
        // Same generation, different slot: distinct.
        assert_ne!(Handle::new(7, g2), Handle::new(8, g2));
    }
}
