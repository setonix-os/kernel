// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded, allocation-free decoding of firmware-reported RAM.
//!
//! The report is diagnostic. The eventual allocator needs a separate map
//! that accounts for reservations and kernel ownership.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

pub mod fdt;
pub mod pvh;

/// A checked, nonempty contiguous interval in physical address space.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PhysRange {
    base: u64,
    end: u64,
}

impl PhysRange {
    /// Constructs a range if its size is nonzero and its end is representable.
    #[must_use]
    const fn new(base: u64, size: u64) -> Option<Self> {
        if size == 0 {
            return None;
        }
        match base.checked_add(size) {
            Some(end) => Some(Self { base, end }),
            None => None,
        }
    }

    /// The first byte of this interval.
    #[must_use]
    pub const fn base(&self) -> u64 {
        self.base
    }

    /// The number of bytes in this interval.
    #[must_use]
    pub const fn size(&self) -> u64 {
        self.end - self.base
    }
}

/// Up to 256 disjoint RAM ranges described by the firmware.
#[derive(Debug)]
pub struct ReportedRam {
    ranges: [Option<PhysRange>; 256],
    count: usize,
}

impl ReportedRam {
    const fn new() -> Self {
        Self {
            ranges: [None; 256],
            count: 0,
        }
    }

    /// Lists the reported intervals in firmware order.
    pub fn ranges(&self) -> impl Iterator<Item = PhysRange> + '_ {
        self.ranges.iter().take(self.count).copied().flatten()
    }

    fn push(&mut self, range: PhysRange) -> bool {
        if self
            .ranges()
            .any(|old| old.base < range.end && range.base < old.end)
        {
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
