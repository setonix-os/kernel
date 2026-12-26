// SPDX-License-Identifier: GPL-3.0-or-later

//! Candidate physical frames for the direct-boot diagnostic (RFC-0005 §4).

use super::{DisjointRanges, PhysRange, ReportedRam};
use core::ops::Range;

/// Both ports use a 4 KiB base granule.
pub const FRAME_SIZE: u64 = 4096;

/// Firmware exclusions, kept separate from the installed RAM report.
#[derive(Debug)]
pub struct Reservations(pub(super) DisjointRanges);

impl Default for Reservations {
    fn default() -> Self {
        Self(DisjointRanges::new())
    }
}

impl ReportedRam {
    /// List ascending, whole-frame runs above the linked boot image.
    ///
    /// Both direct loaders put their handoff data below the image. Withhold
    /// that entire prefix, the image (including its stack) and every frame
    /// touching an exclusion. The board supplies an exclusive RAM ceiling.
    /// The resulting physical byte ranges confer no mapping or ownership.
    ///
    /// Returns `None` if any image byte is outside the board's RAM, missing
    /// from the report or reserved by firmware. A valid plan can be empty.
    #[must_use]
    pub fn frame_runs<'a>(
        &'a self,
        reserved: &'a Reservations,
        image_base: u64,
        image_size: u64,
        ceiling: u64,
    ) -> Option<FrameRuns<'a>> {
        let image = PhysRange::new(image_base, image_size)?;
        if image.end.get() > ceiling
            || !self.covers(image_base, image_size)
            || reserved.0.overlaps(image)
        {
            return None;
        }
        Some(FrameRuns {
            ram: &self.0,
            reserved: &reserved.0,
            remaining: image.end.get()..ceiling,
        })
    }
}

/// Whole-frame candidates produced only by [`ReportedRam::frame_runs`].
#[derive(Clone, Debug)]
pub struct FrameRuns<'a> {
    ram: &'a DisjointRanges,
    reserved: &'a DisjointRanges,
    remaining: Range<u64>,
}

impl Iterator for FrameRuns<'_> {
    type Item = PhysRange;

    fn next(&mut self) -> Option<Self::Item> {
        next_run(self.ram, self.reserved, &mut self.remaining)
    }
}

impl DisjointRanges {
    // Membership cannot change before the next start or the containing
    // interval's end. The ranges are disjoint but may arrive in any order.
    fn segment(&self, at: u64, limit: u64) -> (bool, u64) {
        let mut next = limit;
        for range in self.ranges() {
            if range.base > at {
                next = next.min(range.base);
            } else if range.end.get() > at {
                return (true, limit.min(range.end.get()));
            }
        }
        (false, next)
    }
}

// Visit boundaries, never individual bytes or pages. Each step consumes at
// least one of the two bounded lists' endpoints or reaches the board limit.
fn next_run(
    ram: &DisjointRanges,
    reserved: &DisjointRanges,
    remaining: &mut Range<u64>,
) -> Option<PhysRange> {
    let mut start = None;
    while !remaining.is_empty() {
        let at = remaining.start;
        let (installed, end) = ram.segment(at, remaining.end);
        let (excluded, end) = reserved.segment(at, end);
        debug_assert!(end > at);
        remaining.start = end;
        if installed && !excluded {
            start.get_or_insert(at);
        } else if let Some(base) = start.take()
            && let Some(run) = whole_frames(base, at)
        {
            return Some(run);
        }
    }
    whole_frames(start?, remaining.end)
}

// Round only after coalescing adjacent banks. A bank boundary may bisect
// an otherwise complete frame. A one-byte hole must still cost that frame.
fn whole_frames(base: u64, end: u64) -> Option<PhysRange> {
    let first = base.checked_next_multiple_of(FRAME_SIZE)?;
    let limit = end - end % FRAME_SIZE;
    PhysRange::new(first, limit.checked_sub(first)?)
}
