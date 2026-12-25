// SPDX-License-Identifier: GPL-3.0-or-later

//! Exercise the boot diagnostic through its register interface (RFC-0007 §§3–7, 11).

#![forbid(unsafe_code)]

use setonix_capability::{Capability, CapabilityTable, Generation, Handle, ObjectRef, Rights};
use setonix_invocation::{
    CALL, CAP_CLOSE, CAP_DERIVE, CAP_RIGHTS, Console, Registers, THREAD_EXIT, WRITE_TAG, YIELD,
    dispatch,
};
use std::cell::{Cell, RefCell};

type Table<'a> = CapabilityTable<&'a Device, 2>;

#[derive(Debug)]
struct Device {
    generation: Cell<Generation>,
    capacity: u8,
    output: RefCell<Vec<u8>>,
    polls: Cell<u8>,
}

impl Device {
    const fn new(capacity: u8) -> Self {
        Self {
            generation: Cell::new(Generation::FIRST),
            capacity,
            output: RefCell::new(Vec::new()),
            polls: Cell::new(0),
        }
    }

    #[expect(
        clippy::expect_used,
        reason = "a fresh two-slot table must issue a handle"
    )]
    fn grant(&self, rights: Rights) -> (Table<'_>, Registers) {
        let mut table = Table::new();
        let handle = table
            .insert(Capability::mint(self, rights))
            .expect("free slot");
        // Fill even unused inputs so comparing whole replies detects leaked words.
        let request = Registers {
            number: CALL,
            handle: handle.to_word().expect("first slot and generation fit"),
            tag: WRITE_TAG,
            words: [
                24,
                0x4443_4241_ff0d_0a00,
                0x706f_6e6d_6c6b_6a69,
                0x5857_5655_5453_5251,
            ],
            reply: u64::MAX,
            detail: u64::MAX,
        };
        (table, request)
    }
}

impl ObjectRef for &Device {
    fn current_generation(&self) -> Generation {
        self.generation.get()
    }
}

impl Console for &Device {
    fn try_write_byte(&self, byte: u8) -> bool {
        assert!(self.polls.get() < 24, "write exceeded the poll budget");
        self.polls.set(self.polls.get() + 1);
        let mut output = self.output.borrow_mut();
        if output.len() == usize::from(self.capacity) {
            return false;
        }
        output.push(byte);
        true
    }
}

fn transport_error(number: u64, detail: u64) -> Registers {
    Registers {
        number,
        detail,
        ..Registers::default()
    }
}

fn method_error(label: u64) -> Registers {
    Registers {
        tag: label << 16,
        ..Registers::default()
    }
}

fn written(count: u8) -> Registers {
    Registers {
        tag: 1,
        words: [u64::from(count), 0, 0, 0],
        ..Registers::default()
    }
}

#[test]
fn only_the_callers_write_grant_can_reach_the_device() {
    let device = Device::new(24);
    let (mut writer, request) = device.grant(Rights::WRITE);
    let invalid = Some(transport_error(3, 0));
    assert_eq!(dispatch(request, &mut Table::new()), invalid);
    for handle in [0, 1, request.handle | 1, u64::MAX] {
        assert_eq!(
            dispatch(Registers { handle, ..request }, &mut writer),
            invalid
        );
    }
    let other = Rights::READ
        .union(Rights::DUPLICATE)
        .union(Rights::TRANSFER)
        .union(Rights::REVOKE);
    for rights in [Rights::NONE, Rights::READ, other] {
        let (mut reader, _) = device.grant(rights);
        assert_eq!(dispatch(request, &mut reader), Some(transport_error(6, 0)));
    }
    assert_eq!(device.polls.get(), 0);
}

#[test]
#[expect(
    clippy::expect_used,
    reason = "one reuse cannot exhaust either generation"
)]
fn slot_reuse_and_object_destruction_each_invalidate_a_write() {
    let device = Device::new(24);
    let (mut table, old) = device.grant(Rights::WRITE);
    let handle = Handle::from_word(old.handle).expect("issued handle");
    let cap = table.remove(handle).expect("live slot");
    let replacement = table.insert(cap).expect("recycled slot");
    let invalid = Some(transport_error(3, 0));
    assert_eq!(dispatch(old, &mut table), invalid);
    assert_eq!(device.polls.get(), 0);

    let current = Registers {
        handle: replacement.to_word().expect("second generation"),
        ..old
    };
    assert_eq!(dispatch(current, &mut table), Some(written(24)));
    device
        .generation
        .set(Generation::FIRST.next().expect("second generation"));
    // The diagnostic maps both stale cases to InvalidHandle until increment 14.
    assert_eq!(dispatch(current, &mut table), invalid);
    assert_eq!(device.polls.get(), 24);
}

#[test]
fn writes_verbatim_little_endian_prefixes_and_stops_at_the_first_busy_poll() {
    let payload = b"\0\n\r\xffABCDijklmnopQRSTUVWX";
    for count in 0_u8..=24 {
        for capacity in 0..=24 {
            let device = Device::new(capacity);
            let (mut table, mut request) = device.grant(Rights::WRITE);
            request.words[0] = u64::from(count);
            let accepted = count.min(capacity);
            assert_eq!(
                dispatch(request, &mut table),
                Some(written(accepted)),
                "count {count}, capacity {capacity}"
            );
            assert_eq!(device.polls.get(), accepted + u8::from(count > capacity));
            assert_eq!(
                Some(device.output.borrow().as_slice()),
                payload.get(..usize::from(accepted))
            );
        }
    }
}

#[test]
fn malformed_calls_report_the_failing_layer_without_polling() {
    let device = Device::new(24);
    let (mut table, request) = device.grant(Rights::WRITE);
    let mut check_tag = |tag, expected| {
        assert_eq!(
            dispatch(Registers { tag, ..request }, &mut table),
            Some(expected),
            "{tag:#x}"
        );
    };
    // Every non-zero combination of capability count and reserved bits (7–15).
    for flags in 1..(1 << 9) {
        check_tag(WRITE_TAG | (flags << 7), transport_error(2, 8));
    }
    for length in 0..=127 {
        let expected = match length {
            0..=3 => method_error(2),
            4 => continue,
            5..=64 => transport_error(12, 10),
            _ => transport_error(2, 8),
        };
        check_tag((1 << 16) | length, expected);
    }
    for tag in [4, (2 << 16) | 4, WRITE_TAG | (1 << 63)] {
        check_tag(tag, method_error(13));
    }
    for count in [25, (1 << 32) + 1, u64::MAX] {
        let mut oversized = request;
        oversized.words[0] = count;
        assert_eq!(dispatch(oversized, &mut table), Some(method_error(2)));
    }
    assert_eq!(device.polls.get(), 0);
}

#[test]
fn only_call_interprets_the_input_as_a_console_request() {
    assert_eq!((YIELD, CALL, THREAD_EXIT, WRITE_TAG), (0, 3, 11, 0x1_0004));
    assert_eq!((CAP_DERIVE, CAP_CLOSE, CAP_RIGHTS), (8, 9, 10));
    let device = Device::new(24);
    let (mut table, request) = device.grant(Rights::WRITE);
    let mut invoke = |number| dispatch(Registers { number, ..request }, &mut table);
    assert_eq!(invoke(YIELD), Some(Registers::default()));
    assert_eq!(invoke(u64::MAX), Some(transport_error(1, 0)));
    assert_eq!(invoke(THREAD_EXIT), None);
    assert_eq!(device.polls.get(), 0);
}

const fn cap(number: u64, handle: u64) -> Registers {
    Registers {
        number,
        handle,
        tag: 0,
        words: [0, 0, u64::MAX, u64::MAX],
        reply: u64::MAX,
        detail: u64::MAX,
    }
}

fn result_word(word: u64) -> Registers {
    Registers {
        words: [word, 0, 0, 0],
        ..Registers::default()
    }
}

#[test]
fn derive_requires_duplicate_and_preserves_exactly_the_requested_subset() {
    let device = Device::new(24);
    let named = [
        Rights::DUPLICATE,
        Rights::TRANSFER,
        Rights::READ,
        Rights::WRITE,
        Rights::REVOKE,
    ];
    assert_eq!(named.map(Rights::bits), [1, 2, 4, 8, 16]);
    for held in 0..32_u64 {
        let source = named
            .into_iter()
            .filter(|right| held & u64::from(right.bits()) != 0)
            .fold(Rights::NONE, Rights::union);
        for wanted in 0..32_u64 {
            let (mut table, root) = device.grant(source);
            let mut derive = cap(CAP_DERIVE, root.handle);
            derive.words[0] = wanted;
            let reply = dispatch(derive, &mut table);
            if !source.contains(Rights::DUPLICATE) || wanted & !held != 0 {
                assert_eq!(reply, Some(transport_error(6, 0)), "{held} -> {wanted}");
                assert_eq!(table.len(), 1);
            } else {
                let child = root.handle | 1; // Slot 1, same initial generation.
                assert_eq!(reply, Some(result_word(child)), "{held} -> {wanted}");
                assert_eq!(
                    dispatch(cap(CAP_RIGHTS, child), &mut table),
                    Some(result_word(wanted))
                );
            }
            assert_eq!(
                dispatch(cap(CAP_RIGHTS, root.handle), &mut table),
                Some(result_word(held))
            );
        }
    }
    assert_eq!(device.polls.get(), 0);
}

#[test]
fn invalid_capability_arguments_leave_the_table_untouched() {
    let device = Device::new(24);
    let (mut table, root) = device.grant(Rights::ALL);
    for number in [CAP_DERIVE, CAP_RIGHTS, CAP_CLOSE] {
        for handle in [0, 1, root.handle | 1, u64::MAX] {
            assert_eq!(
                dispatch(cap(number, handle), &mut table),
                Some(transport_error(3, 0))
            );
        }
        let mut bad = cap(number, root.handle);
        for tag in [1, 1 << 7, WRITE_TAG, 1 << 63] {
            bad.tag = tag;
            assert_eq!(dispatch(bad, &mut table), Some(transport_error(2, 8)));
        }
    }
    let mut derive = cap(CAP_DERIVE, root.handle);
    for bit in 5..64 {
        derive.words[0] = (1 << bit) | 1;
        assert_eq!(dispatch(derive, &mut table), Some(transport_error(2, 1)));
    }
    derive.words[0] = 0;
    for badge in [1, 1 << 63] {
        derive.words[1] = badge;
        assert_eq!(dispatch(derive, &mut table), Some(transport_error(2, 2)));
    }
    // Neither the parent's authority nor the next unused generation changed.
    assert_eq!(table.len(), 1);
    assert_eq!(
        dispatch(cap(CAP_RIGHTS, root.handle), &mut table),
        Some(result_word(31))
    );
    assert_eq!(
        dispatch(cap(CAP_DERIVE, root.handle), &mut table),
        Some(result_word(root.handle | 1))
    );
    assert_eq!(device.polls.get(), 0);
}

#[test]
#[expect(clippy::expect_used, reason = "a single generation bump must fit")]
fn close_reclaims_slots_even_after_object_destruction() {
    let device = Device::new(24);
    let (mut table, root) = device.grant(Rights::DUPLICATE);
    let derive = cap(CAP_DERIVE, root.handle);
    let child = root.handle | 1;
    let close = cap(CAP_CLOSE, child);
    let invalid = Some(transport_error(3, 0));
    let closed = Some(Registers::default());
    assert_eq!(dispatch(derive, &mut table), Some(result_word(child)));
    assert_eq!(dispatch(derive, &mut table), Some(transport_error(7, 0)));
    assert_eq!(dispatch(close, &mut table), closed);
    assert_eq!(dispatch(close, &mut table), invalid);

    let next = Generation::FIRST.next().expect("second generation");
    let replacement = Handle::new(1, next).to_word().expect("recycled slot");
    assert_eq!(dispatch(derive, &mut table), Some(result_word(replacement)));
    for number in [CAP_DERIVE, CAP_RIGHTS, CAP_CLOSE] {
        assert_eq!(dispatch(cap(number, child), &mut table), invalid);
    }
    device.generation.set(next);
    assert_eq!(dispatch(derive, &mut table), invalid);
    assert_eq!(dispatch(cap(CAP_RIGHTS, replacement), &mut table), invalid);
    for handle in [root.handle, replacement] {
        assert_eq!(dispatch(cap(CAP_CLOSE, handle), &mut table), closed);
    }
    assert!(table.is_empty());
    assert_eq!(device.polls.get(), 0);
}
