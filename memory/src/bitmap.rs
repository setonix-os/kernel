// SPDX-License-Identifier: GPL-3.0-or-later

//! Single-owner frame bookkeeping for RFC-0005 §4. This model touches only
//! the caller's bitmap. A recorded address grants no access to the frame.

use super::{FRAME_SIZE, FrameRuns, PhysRange};
use core::cell::Cell;

const SHIFT: u32 = FRAME_SIZE.ilog2();
const WORD_BITS: usize = 64;

/// One bit per physical frame between the first and last candidates.
///
/// A set bit means available. Holes, reservations and padding stay clear.
/// The exclusive storage borrow and `Cell` restrict this to one owner.
#[derive(Debug)]
pub struct FrameBitmap<'a> {
    first: u64,
    words: &'a [Cell<u64>],
}

impl FrameRuns<'_> {
    /// Index the remaining candidates in caller-supplied scratch words.
    ///
    /// An empty inventory or insufficient space returns `None` before any
    /// write. The caller must keep the metadata itself out of the inventory
    /// and use only one live bitmap for a given physical region.
    pub fn bitmap(self, storage: &mut [u64]) -> Option<FrameBitmap<'_>> {
        let first = self.clone().next()?.base() >> SHIFT;
        let end = self.clone().last()?.end.get() >> SHIFT;
        let span = usize::try_from(end - first).ok()?;
        let words = storage.get_mut(..span.div_ceil(WORD_BITS))?;
        words.fill(0);
        let bitmap = FrameBitmap {
            first,
            words: Cell::from_mut(words).as_slice_of_cells(),
        };
        for run in self {
            let offset = usize::try_from((run.base() >> SHIFT) - first).ok()?;
            let count = usize::try_from(run.size() >> SHIFT).ok()?;
            // The input runs are disjoint and the words started clear.
            bitmap.flip_run(offset, count);
        }
        Some(bitmap)
    }
}

impl FrameBitmap<'_> {
    // Skip whole words first so marking a run does not rescan its prefix.
    fn bits(&self, offset: usize) -> impl Iterator<Item = (&Cell<u64>, u64)> {
        self.words
            .iter()
            .skip(offset >> WORD_BITS.ilog2())
            .flat_map(|word| (0..WORD_BITS).map(move |bit| (word, 1_u64 << bit)))
            .skip(offset % WORD_BITS)
    }

    // Both transitions use the same operation. The caller establishes the
    // prior state for the whole run before changing a single bit.
    fn flip_run(&self, offset: usize, count: usize) {
        for (word, mask) in self.bits(offset).take(count) {
            word.set(word.get() ^ mask);
        }
    }

    /// Reserve the lowest contiguous run at the requested physical alignment.
    /// Count and alignment are in frames. Alignment must be a power of two.
    /// An invalid or unsatisfied request leaves the bitmap unchanged.
    #[must_use]
    pub fn reserve(&self, count: u64, alignment: u64) -> Option<FrameLease<'_>> {
        if count == 0 || !alignment.is_power_of_two() {
            return None;
        }
        let count = usize::try_from(count).ok()?;
        let mut available = 0;
        let mut start = 0;
        for (offset, (word, mask)) in self.bits(0).enumerate() {
            if word.get() & mask == 0 {
                available = 0;
                continue;
            }
            if available == 0 {
                let frame = self.first + u64::try_from(offset).ok()?;
                if !frame.is_multiple_of(alignment) {
                    continue;
                }
                start = offset;
            }
            available += 1;
            if available == count {
                let base = (self.first + u64::try_from(start).ok()?) << SHIFT;
                let range = PhysRange::new(base, u64::try_from(count).ok()? << SHIFT)?;
                // Every bit in this run was observed set during the scan.
                self.flip_run(start, count);
                return Some(FrameLease {
                    bitmap: self,
                    range,
                    start,
                    count,
                });
            }
        }
        None
    }
}

/// A unique claim in one bitmap. Dropping it without explicit release
/// leaves the frames unavailable. There is no free-by-address operation.
///
/// ```compile_fail,E0382
/// use setonix_memory::FrameLease;
/// fn double_release(lease: FrameLease<'_>) {
///     lease.release();
///     lease.release();
/// }
/// ```
///
/// ```compile_fail,E0599
/// use setonix_memory::FrameLease;
/// fn duplicate(lease: FrameLease<'_>) {
///     let copy = lease.clone();
///     copy.release();
///     lease.release();
/// }
/// ```
#[derive(Debug)]
pub struct FrameLease<'a> {
    bitmap: &'a FrameBitmap<'a>,
    range: PhysRange,
    start: usize,
    count: usize,
}

impl FrameLease<'_> {
    /// The physical byte interval recorded by this claim.
    #[must_use]
    pub const fn range(&self) -> PhysRange {
        self.range
    }

    /// Give the exact run back to its original bitmap, consuming the claim.
    pub fn release(self) {
        // Only this non-copyable lease can return this run. Other
        // reservations skip its clear bits for the lifetime of the claim.
        self.bitmap.flip_run(self.start, self.count);
    }
}
