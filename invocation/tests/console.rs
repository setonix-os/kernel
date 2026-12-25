// SPDX-License-Identifier: GPL-3.0-or-later

//! Exercise the boot diagnostic through its register interface (RFC-0007 §§3–7, 11).

use setonix_capability::{Capability, CapabilityTable, Generation, Handle, ObjectRef, Rights};
use setonix_invocation::{CALL, Console, Registers, THREAD_EXIT, WRITE_TAG, YIELD, dispatch};
use std::cell::{Cell, RefCell};

type Table<'a> = CapabilityTable<&'a Device, 1>;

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
        reason = "a fresh one-slot table must issue a handle"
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
    let (writer, request) = device.grant(Rights::WRITE);
    let invalid = Some(transport_error(3, 0));
    assert_eq!(dispatch(request, &Table::new()), invalid);
    for handle in [0, 1, request.handle | 1, u64::MAX] {
        assert_eq!(dispatch(Registers { handle, ..request }, &writer), invalid);
    }
    let other = Rights::READ
        .union(Rights::DUPLICATE)
        .union(Rights::TRANSFER)
        .union(Rights::REVOKE);
    for rights in [Rights::NONE, Rights::READ, other] {
        let (reader, _) = device.grant(rights);
        assert_eq!(dispatch(request, &reader), Some(transport_error(6, 0)));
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
    assert_eq!(dispatch(old, &table), invalid);
    assert_eq!(device.polls.get(), 0);

    let current = Registers {
        handle: replacement.to_word().expect("second generation"),
        ..old
    };
    assert_eq!(dispatch(current, &table), Some(written(24)));
    device
        .generation
        .set(Generation::FIRST.next().expect("second generation"));
    // The diagnostic maps both stale cases to InvalidHandle until increment 14.
    assert_eq!(dispatch(current, &table), invalid);
    assert_eq!(device.polls.get(), 24);
}

#[test]
fn writes_verbatim_little_endian_prefixes_and_stops_at_the_first_busy_poll() {
    let payload = b"\0\n\r\xffABCDijklmnopQRSTUVWX";
    for count in 0_u8..=24 {
        for capacity in 0..=24 {
            let device = Device::new(capacity);
            let (table, mut request) = device.grant(Rights::WRITE);
            request.words[0] = u64::from(count);
            let accepted = count.min(capacity);
            assert_eq!(
                dispatch(request, &table),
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
    let (table, request) = device.grant(Rights::WRITE);
    let check_tag = |tag, expected| {
        assert_eq!(
            dispatch(Registers { tag, ..request }, &table),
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
        assert_eq!(dispatch(oversized, &table), Some(method_error(2)));
    }
    assert_eq!(device.polls.get(), 0);
}

#[test]
fn only_call_interprets_the_input_as_a_console_request() {
    assert_eq!((YIELD, CALL, THREAD_EXIT, WRITE_TAG), (0, 3, 11, 0x1_0004));
    let device = Device::new(24);
    let (table, request) = device.grant(Rights::WRITE);
    let invoke = |number| dispatch(Registers { number, ..request }, &table);
    assert_eq!(invoke(YIELD), Some(Registers::default()));
    assert_eq!(invoke(u64::MAX), Some(transport_error(1, 0)));
    assert_eq!(invoke(THREAD_EXIT), None);
    assert_eq!(device.polls.get(), 0);
}
