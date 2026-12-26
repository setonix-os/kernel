// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded firmware memory discovery and physical frame bookkeeping.
//!
//! The raw report describes installed RAM. Boot diagnostics can also count
//! whole frames after the image while excluding firmware reservations.
//! A scratch bitmap models reservations without accessing physical frames.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

use core::num::NonZeroU64;

mod bitmap;
#[cfg(test)]
mod bitmap_tests;
pub mod fdt;
#[cfg(test)]
mod frame_tests;
mod frames;
pub mod pvh;

pub use bitmap::{FrameBitmap, FrameLease};
pub use frames::{FRAME_SIZE, FrameRuns, Reservations};

/// A checked, nonempty contiguous interval in physical address space.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PhysRange {
    base: u64,
    // Every nonempty interval ends above zero. This also lets unused slots
    // share the end field instead of carrying a separate tag on the boot stack.
    end: NonZeroU64,
}

impl PhysRange {
    /// Constructs a range if its size is nonzero and its end is representable.
    #[must_use]
    fn new(base: u64, size: u64) -> Option<Self> {
        if size == 0 {
            return None;
        }
        let end = NonZeroU64::new(base.checked_add(size)?)?;
        Some(Self { base, end })
    }

    /// The first byte of this interval.
    #[must_use]
    pub const fn base(&self) -> u64 {
        self.base
    }

    /// The number of bytes in this interval.
    #[must_use]
    pub const fn size(&self) -> u64 {
        self.end.get() - self.base
    }
}

/// Up to 256 disjoint RAM ranges described by the firmware.
#[derive(Debug)]
pub struct ReportedRam(DisjointRanges);

impl ReportedRam {
    /// Lists the reported intervals in firmware order.
    pub fn ranges(&self) -> impl Iterator<Item = PhysRange> + '_ {
        self.0.ranges()
    }

    /// Whether installed RAM covers every byte of a nonempty physical span.
    ///
    /// Rejects a wrapping end. Adjacent banks can cover one span in any
    /// firmware order. This test says nothing about ownership or reservations.
    #[must_use]
    pub fn covers(&self, base: u64, size: u64) -> bool {
        let Some(span) = PhysRange::new(base, size) else {
            return false;
        };
        // The banks are disjoint, so their intersections with the requested
        // span count each byte at most once and the sum cannot exceed size.
        self.ranges()
            .map(|bank| {
                let start = span.base.max(bank.base);
                let end = span.end.min(bank.end);
                end.get().saturating_sub(start)
            })
            .sum::<u64>()
            == size
    }
}

/// Bounded scratch space for one kind of physical interval at a time.
#[derive(Debug)]
struct DisjointRanges {
    ranges: [Option<PhysRange>; 256],
    count: usize,
}

// Keep the range array within 4 KiB on the 64 KiB boot stack.
const _: () = assert!(size_of::<Option<PhysRange>>() <= 16);

impl DisjointRanges {
    const fn new() -> Self {
        Self {
            ranges: [None; 256],
            count: 0,
        }
    }

    fn ranges(&self) -> impl Iterator<Item = PhysRange> + '_ {
        self.ranges.iter().take(self.count).copied().flatten()
    }

    fn overlaps(&self, range: PhysRange) -> bool {
        self.ranges()
            .any(|old| old.base < range.end.get() && range.base < old.end.get())
    }

    fn push(&mut self, range: PhysRange) -> bool {
        if self.overlaps(range) {
            return false;
        }
        let Some(slot) = self.ranges.get_mut(self.count) else {
            return false;
        };
        *slot = Some(range);
        self.count += 1;
        true
    }
}

/// A read-only bounded firmware byte source.
pub trait FirmwareBytes {
    /// The number of readable bytes.
    fn len(&self) -> usize;

    /// Whether the source is empty.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Reads one byte, returning `None` if it is outside the source.
    fn byte(&self, offset: usize) -> Option<u8>;

    /// Reads a fixed-width field without passing the source's end.
    fn array<const N: usize>(&self, offset: usize) -> Option<[u8; N]> {
        if offset.checked_add(N)? > self.len() {
            return None;
        }
        let mut bytes = [0; N];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = self.byte(offset + index)?;
        }
        Some(bytes)
    }
}

impl FirmwareBytes for [u8] {
    fn len(&self) -> usize {
        <[u8]>::len(self)
    }

    fn byte(&self, offset: usize) -> Option<u8> {
        self.get(offset).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firmware_fields_may_end_exactly_at_the_source_boundary() {
        let empty = b"".as_slice();
        assert!(FirmwareBytes::is_empty(empty));
        assert_eq!(empty.array::<1>(0), None);

        let bytes = b"abc".as_slice();
        assert!(!FirmwareBytes::is_empty(bytes));
        assert_eq!(bytes.array(1), Some(*b"bc"));
        assert_eq!(bytes.array::<2>(2), None);
        assert_eq!(bytes.array::<2>(usize::MAX), None);
    }

    #[test]
    fn every_slot_can_hold_a_nonempty_range_including_address_zero() {
        let mut report = DisjointRanges::new();
        for base in 0..256 {
            assert!(PhysRange::new(base, 1).is_some_and(|range| report.push(range)));
        }
        assert_eq!(report.ranges().count(), 256);
        assert_eq!(report.ranges().next().map(|range| range.base()), Some(0));
        assert!(PhysRange::new(256, 1).is_some_and(|range| !report.push(range)));
    }

    #[test]
    fn coverage_counts_every_byte_across_unordered_banks() {
        let mut banks = DisjointRanges::new();
        for (start, size) in [(7, 2), (1, 3), (10, 4), (4, 3)] {
            assert!(PhysRange::new(start, size).is_some_and(|bank| banks.push(bank)));
        }
        let ram = ReportedRam(banks);
        for start in 0..=15 {
            for size in 0..=16 {
                let expected = size != 0
                    && (start..start + size).all(|address| matches!(address, 1..=8 | 10..=13));
                assert_eq!(
                    ram.covers(start, size),
                    expected,
                    "base {start}, size {size}"
                );
            }
        }
    }

    #[test]
    fn coverage_rejects_empty_or_wrapping_spans_even_with_maximal_ram() {
        let mut banks = DisjointRanges::new();
        assert!(PhysRange::new(0, 1).is_some_and(|bank| banks.push(bank)));
        assert!(PhysRange::new(1, u64::MAX - 1).is_some_and(|bank| banks.push(bank)));
        let ram = ReportedRam(banks);
        assert!(ram.covers(0, u64::MAX));
        assert!(ram.covers(u64::MAX - 1, 1));
        assert!(!ram.covers(0, 0));
        assert!(!ram.covers(u64::MAX, 1));
        assert!(!ram.covers(1, u64::MAX));
    }

    #[test]
    fn end_may_reach_the_largest_address_without_wrapping() {
        assert_eq!(PhysRange::new(0, 0), None);
        assert_eq!(PhysRange::new(1, 0), None);
        assert_eq!(PhysRange::new(u64::MAX, 1), None);
        let range = PhysRange::new(0, u64::MAX);
        assert_eq!(range.map(|range| range.size()), Some(u64::MAX));
    }
}
