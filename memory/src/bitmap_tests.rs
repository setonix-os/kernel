// SPDX-License-Identifier: GPL-3.0-or-later

use super::{DisjointRanges, PhysRange, ReportedRam, Reservations};
use std::{collections::BTreeSet, vec::Vec};

const PAGE: u64 = 4096;

fn ram(banks: &[(u64, u64)]) -> ReportedRam {
    let mut list = DisjointRanges::new();
    for &(first, end) in banks {
        let bank = PhysRange::new(first * PAGE, (end - first) * PAGE);
        assert!(bank.is_some_and(|span| list.push(span)));
    }
    ReportedRam(list)
}

const fn bytes(range: PhysRange) -> (u64, u64) {
    (range.base(), range.size())
}

#[test]
fn construction_checks_the_full_span_before_writing() -> Result<(), &'static str> {
    let ram = ram(&[(0, 2), (65, 66)]);
    let reserved = Reservations::default();
    let plan = |end| ram.frame_runs(&reserved, 0, PAGE, end).ok_or("valid image");
    let mut short = [0x55];
    assert!(plan(PAGE)?.bitmap(&mut short).is_none());
    assert!(plan(66 * PAGE)?.bitmap(&mut short).is_none());
    assert_eq!(short, [0x55]);
    let mut storage = [u64::MAX; 3];
    let bitmap = plan(66 * PAGE)?
        .bitmap(&mut storage)
        .ok_or("two words fit")?;
    assert!(bitmap.reserve(2, 1).is_none());
    assert_eq!(
        bitmap.reserve(1, 1).ok_or("first bank")?.range().base(),
        PAGE
    );
    assert_eq!(storage, [0, 1, u64::MAX]);
    Ok(())
}

#[test]
fn rejects_invalid_requests_before_selecting_the_last_complete_page() -> Result<(), &'static str> {
    let top = u64::MAX >> 12;
    let ram = ram(&[(top - 2, top)]);
    let mut words = [u64::MAX];
    let base = (top - 2) * PAGE;
    let bitmap = ram
        .frame_runs(&Reservations::default(), base, PAGE, u64::MAX)
        .ok_or("valid high image")?
        .bitmap(&mut words)
        .ok_or("one bit")?;
    for (count, alignment) in [(0, 1), (1, 0), (1, 3), (u64::MAX, 1), (1, 1 << 63)] {
        assert!(bitmap.reserve(count, alignment).is_none());
    }
    let last = bitmap.reserve(1, 2).ok_or("last aligned frame")?;
    assert_eq!(bytes(last.range()), ((top - 1) * PAGE, PAGE));
    assert!(bitmap.reserve(1, 1).is_none());
    last.release();
    assert_eq!(words, [1]);
    Ok(())
}

#[test]
fn aligned_lease_spans_three_words_without_disturbing_neighbours() -> Result<(), &'static str> {
    let ram = ram(&[(0, 133)]);
    let reserved = Reservations::default();
    let mut words = [u64::MAX; 3];
    let bitmap = ram
        .frame_runs(&reserved, PAGE, 2 * PAGE, 133 * PAGE)
        .ok_or("valid image")?
        .bitmap(&mut words)
        .ok_or("space for 130 bits")?;

    // Bit zero represents frame 3. Frames 64..132 occupy bits 61..129.
    // Frame 3 meets this modulus, but 3 is not a power-of-two alignment.
    assert!(bitmap.reserve(1, 3).is_none());
    let middle = bitmap.reserve(68, 64).ok_or("aligned run")?;
    assert_eq!(bytes(middle.range()), (64 * PAGE, 68 * PAGE));
    assert!(bitmap.reserve(62, 1).is_none());
    // Let both neighbours go out of scope without releasing them.
    let first = bitmap.reserve(61, 1).ok_or("prefix")?.range();
    let last = bitmap.reserve(1, 1).ok_or("suffix")?.range();
    assert_eq!(bytes(first), (3 * PAGE, 61 * PAGE));
    assert_eq!(bytes(last), (132 * PAGE, PAGE));
    assert!(bitmap.reserve(1, 1).is_none());

    middle.release();
    assert!(bitmap.reserve(69, 1).is_none());
    let reused = bitmap.reserve(68, 1).ok_or("released run")?;
    assert_eq!(bytes(reused.range()), (64 * PAGE, 68 * PAGE));
    assert!(bitmap.reserve(1, 1).is_none());
    Ok(())
}

#[test]
fn churn_matches_a_set_of_free_physical_frames() -> Result<(), &'static str> {
    let ram = ram(&[(20, 32), (0, 17)]);
    let mut reserved = Reservations::default();
    let byte = PhysRange::new(10 * PAGE + 1, 1).ok_or("reserved byte")?;
    assert!(reserved.0.push(byte));
    let mut words = [0];
    let bitmap = ram
        .frame_runs(&reserved, PAGE, 2 * PAGE, 32 * PAGE)
        .ok_or("valid image")?
        .bitmap(&mut words)
        .ok_or("space for 29 bits")?;

    // Exclude the image and its prefix, frame 10 and the gap between banks.
    let mut free: BTreeSet<u64> = (3..10).chain(11..17).chain(20..32).collect();
    let mut live = Vec::new();
    let requests = [(3, 1), (2, 4), (6, 2), (5, 8), (2, 2), (1, 1), (8, 1)];
    for (step, (count, alignment)) in requests.into_iter().cycle().take(35).enumerate() {
        let start = free.iter().copied().find(|&base| {
            base.is_multiple_of(alignment) && (base..base + count).all(|pfn| free.contains(&pfn))
        });
        let lease = bitmap.reserve(count, alignment);
        assert_eq!(
            lease.as_ref().map(|run| bytes(run.range())),
            start.map(|base| (base * PAGE, count * PAGE)),
            "step {step}, count {count}, alignment {alignment}"
        );
        if let (Some(base), Some(run)) = (start, lease) {
            let span = base..base + count;
            for pfn in span.clone() {
                assert!(free.remove(&pfn));
            }
            live.push((span, run));
        }
        if step % 2 == 1 && live.len() > 1 {
            let (span, run) = live.swap_remove(step % live.len());
            run.release();
            free.extend(span);
        }
    }

    for pfn in free {
        let frame = bitmap.reserve(1, 1).ok_or("remaining frame")?;
        assert_eq!(bytes(frame.range()), (pfn * PAGE, PAGE));
    }
    assert!(bitmap.reserve(1, 1).is_none());
    Ok(())
}
