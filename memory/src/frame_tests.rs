// SPDX-License-Identifier: GPL-3.0-or-later

use super::{DisjointRanges, PhysRange, ReportedRam, Reservations};
use std::{vec, vec::Vec};

const PAGE: u64 = 4096;

fn ranges(bounds: &[(u64, u64)]) -> DisjointRanges {
    let mut list = DisjointRanges::new();
    for &(base, end) in bounds {
        assert!(PhysRange::new(base, end - base).is_some_and(|span| list.push(span)));
    }
    list
}

// Use half-open bounds for the maps and results. Keep the image size explicit
// so that even an image whose end wraps can reach the public entry point.
fn runs(
    banks: &[(u64, u64)],
    exclusions: &[(u64, u64)],
    image_base: u64,
    image_size: u64,
    ceiling: u64,
) -> Option<Vec<(u64, u64)>> {
    let ram = ReportedRam(ranges(banks));
    let reserved = Reservations(ranges(exclusions));
    let plan = ram.frame_runs(&reserved, image_base, image_size, ceiling)?;
    Some(
        plan.map(|run| (run.base(), run.base() + run.size()))
            .collect(),
    )
}

#[test]
fn unordered_banks_match_a_frame_by_frame_model() {
    // Both the image and the first candidate frame straddle bank boundaries.
    // A single missing or reserved byte costs precisely its containing frame.
    for hole in [4 * PAGE - 1, 4 * PAGE, 4 * PAGE + 1] {
        let banks = [
            (hole + 1, 9 * PAGE),
            (PAGE + 1, 2 * PAGE + 1),
            (0, PAGE + 1),
            (2 * PAGE + 1, hole),
        ];
        for byte in [2 * PAGE, hole, 6 * PAGE - 1, 6 * PAGE, 8 * PAGE] {
            let reserved = [(byte, byte + 1), (0, PAGE)];
            let mut expected: Vec<(u64, u64)> = Vec::new();
            for index in 2..8 {
                let base = index * PAGE;
                let frame = base..base + PAGE;
                if frame.contains(&hole) || frame.contains(&byte) {
                    continue;
                }
                if let Some((_, end)) = expected.last_mut()
                    && *end == base
                {
                    *end = frame.end;
                } else {
                    expected.push((base, frame.end));
                }
            }
            assert_eq!(
                runs(&banks, &reserved, PAGE, PAGE, 9 * PAGE - 1),
                Some(expected),
                "hole {hole}, reserved byte {byte}"
            );
        }
    }
}

#[test]
fn reservations_crossing_gaps_clip_both_banks() {
    let banks = [(6 * PAGE, 10 * PAGE), (0, 5 * PAGE), (12 * PAGE, 14 * PAGE)];
    let reserved = [(9 * PAGE, 13 * PAGE), (5 * PAGE - 1, 6 * PAGE + 1)];
    assert_eq!(
        runs(&banks, &reserved, PAGE, PAGE + 1, 12 * PAGE),
        Some(vec![(3 * PAGE, 4 * PAGE), (7 * PAGE, 9 * PAGE)])
    );
}

#[test]
fn an_invalid_image_is_distinct_from_an_empty_plan() {
    let banks = [(0, 3 * PAGE)];
    assert_eq!(runs(&banks, &[], PAGE, 0, 3 * PAGE), None);
    assert_eq!(runs(&banks, &[], PAGE, PAGE, 2 * PAGE - 1), None);
    assert_eq!(runs(&banks, &[], PAGE, PAGE, 2 * PAGE), Some(vec![]));
    // Both ends of the only available interval fall inside the same page.
    assert_eq!(runs(&banks, &[], PAGE, 1, 2 * PAGE - 1), Some(vec![]));
    for byte in [PAGE, PAGE + 1, 2 * PAGE - 1] {
        let missing = [(0, byte), (byte + 1, 3 * PAGE)];
        assert_eq!(runs(&missing, &[], PAGE, PAGE, 3 * PAGE), None);
        assert_eq!(
            runs(&banks, &[(byte, byte + 1)], PAGE, PAGE, 3 * PAGE),
            None
        );
    }
}

#[test]
fn the_last_partial_frame_cannot_wrap_to_address_zero() {
    let banks = [(0, u64::MAX)];
    let top = u64::MAX - (PAGE - 1);
    assert_eq!(runs(&banks, &[], u64::MAX - 1, 2, u64::MAX), None);
    assert_eq!(
        runs(&banks, &[], top - 2 * PAGE, PAGE, u64::MAX),
        Some(vec![(top - PAGE, top)])
    );
    assert_eq!(
        runs(&banks, &[(top, top + 1)], 0, 1, u64::MAX),
        Some(vec![(PAGE, top)])
    );
}
