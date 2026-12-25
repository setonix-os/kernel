// SPDX-License-Identifier: GPL-3.0-or-later

//! Data-only calls between independently authorised peers (RFC-0007 §5).

#![forbid(unsafe_code)]

use setonix_capability::{Capability, CapabilityTable, Generation, Handle, ObjectRef, Rights};
use setonix_invocation::data::{DataError, Endpoint, exchange};
use setonix_invocation::{CALL, Registers};
use std::cell::Cell;

type Table<'a> = CapabilityTable<&'a Port, 2>;

#[derive(Debug)]
struct Port(Cell<Generation>);

impl Port {
    const fn new() -> Self {
        Self(Cell::new(Generation::FIRST))
    }

    #[expect(clippy::expect_used, reason = "a fresh table has a free slot")]
    fn grant(&self, rights: Rights) -> (Table<'_>, Handle) {
        let mut table = Table::new();
        let handle = table
            .insert(Capability::mint(self, rights))
            .expect("free slot");
        (table, handle)
    }
}

impl ObjectRef for &Port {
    fn current_generation(&self) -> Generation {
        self.0.get()
    }
}

impl Endpoint for &Port {
    fn same_endpoint(&self, other: &Self) -> bool {
        std::ptr::eq(*self, *other)
    }
}

#[expect(clippy::expect_used, reason = "issued handles fit the ABI")]
fn call(handle: Handle) -> Registers {
    Registers {
        number: CALL,
        handle: handle.to_word().expect("issued handle"),
        tag: 4,
        words: [u64::MAX, 1 << 63, 2, 3],
        reply: u64::MAX,
        detail: u64::MAX,
    }
}

fn payload(Registers { tag, mut words, .. }: Registers) -> Registers {
    for (index, word) in (0..).zip(&mut words) {
        if index >= tag {
            *word = 0;
        }
    }
    Registers {
        tag,
        words,
        ..Registers::default()
    }
}

#[track_caller]
fn rejected(
    client: &Table<'_>,
    request: Registers,
    server: &Table<'_>,
    receiver: Handle,
    error: DataError,
) {
    let mut delivered = false;
    let result = exchange(client, request, server, receiver, |_| {
        delivered = true;
        Registers::default()
    });
    assert!(!delivered, "rejected request reached the service");
    assert_eq!(result, Err(error), "{request:?}, receiver {receiver:?}");
}

#[test]
#[expect(clippy::expect_used, reason = "the server has a second slot")]
fn only_declared_words_cross_in_either_direction() {
    let port = Port::new();
    let decoy = Port::new();
    let (client, sender) = port.grant(Rights::WRITE);
    let (mut server, _) = decoy.grant(Rights::READ);
    let receiver = server
        .insert(Capability::mint(&port, Rights::READ))
        .expect("second slot");
    assert_ne!(sender, receiver);

    for sent in 0..=4 {
        let request = Registers {
            tag: sent,
            ..call(sender)
        };
        for tag in 0..=4 {
            let reply = Registers {
                tag,
                words: [4, 5, 6, u64::MAX],
                ..call(receiver)
            };
            let result = exchange(&client, request, &server, receiver, |received| {
                assert_eq!(received, payload(request));
                reply
            });
            assert_eq!(result, Ok(payload(reply)));
        }
    }
}

#[test]
fn calls_and_replies_reject_malformed_or_buffered_messages() {
    let port = Port::new();
    let (client, sender) = port.grant(Rights::ALL);
    let (server, receiver) = port.grant(Rights::ALL);
    let request = call(sender);
    let check = |tag, error| {
        let bad = Registers { tag, ..request };
        rejected(&client, bad, &server, receiver, error);
        assert_eq!(
            exchange(&client, request, &server, receiver, |_| bad),
            Err(error),
            "reply tag {tag:#x}"
        );
    };
    for length in 5..=64 {
        check(length, DataError::NoBuffer);
    }
    for count in 1..=3 {
        check((count << 7) | 4, DataError::NoBuffer);
        check((count << 7) | 0x41, DataError::InvalidArgument);
    }
    for length in 65..=127 {
        check(length, DataError::InvalidArgument);
    }
    for bit in 9..64 {
        check((1 << bit) | 4, DataError::InvalidArgument);
    }
}

#[test]
fn only_call_with_write_and_read_on_the_same_object_reaches_the_service() {
    let port = Port::new();
    let other = Port::new();
    let (client, sender) = port.grant(Rights::WRITE);
    let (server, receiver) = port.grant(Rights::READ);
    let request = call(sender);
    for number in [0, 1, 2, 4, 8, 9, 10, 11, u64::MAX] {
        let bad = Registers { number, ..request };
        rejected(&client, bad, &server, receiver, DataError::InvalidOperation);
    }

    let (foreign, handle) = other.grant(Rights::READ);
    assert_eq!(sender, handle);
    rejected(
        &client,
        request,
        &foreign,
        handle,
        DataError::DifferentEndpoint,
    );
    let denied = DataError::InsufficientRights;
    for rights in [Rights::NONE, Rights::READ] {
        let (reader, handle) = port.grant(rights);
        rejected(&reader, call(handle), &server, receiver, denied);
    }
    for rights in [Rights::NONE, Rights::WRITE] {
        let (writer, handle) = port.grant(rights);
        rejected(&client, request, &writer, handle, denied);
    }
}

#[test]
#[expect(
    clippy::expect_used,
    reason = "one slot reuse cannot exhaust a generation"
)]
fn each_side_must_name_a_live_slot_in_its_own_table() {
    let port = Port::new();
    let (mut client, sender) = port.grant(Rights::WRITE);
    let (mut server, receiver) = port.grant(Rights::READ);
    let request = call(sender);
    let invalid = DataError::InvalidHandle;
    for handle in [0, 1, request.handle | 1, u64::MAX] {
        let bad = Registers { handle, ..request };
        rejected(&client, bad, &server, receiver, invalid);
    }
    for handle in [
        Handle::new(1, Generation::FIRST),
        Handle::new(u32::MAX, Generation::FIRST),
    ] {
        rejected(&client, request, &server, handle, invalid);
    }
    let write = client.remove(sender).expect("live writer");
    rejected(&client, request, &server, receiver, invalid);
    let new_sender = client.insert(write).expect("recycled writer slot");
    rejected(&client, request, &server, receiver, invalid);

    let request = call(new_sender);
    let read = server.remove(receiver).expect("live reader");
    rejected(&client, request, &server, receiver, invalid);
    let new_receiver = server.insert(read).expect("recycled reader slot");
    rejected(&client, request, &server, receiver, invalid);
    assert_eq!(
        exchange(
            &client,
            request,
            &server,
            new_receiver,
            std::convert::identity
        ),
        Ok(payload(request))
    );
}

#[test]
#[expect(clippy::expect_used, reason = "a single generation bump must fit")]
fn destruction_during_service_blocks_the_reply_and_subsequent_calls() {
    let port = Port::new();
    let (client, sender) = port.grant(Rights::WRITE);
    let (server, receiver) = port.grant(Rights::READ);
    let request = call(sender);
    let result = exchange(&client, request, &server, receiver, |received| {
        port.0
            .set(Generation::FIRST.next().expect("second generation"));
        received
    });
    assert_ne!(port.0.get(), Generation::FIRST);
    assert_eq!(result, Err(DataError::InvalidHandle));
    rejected(
        &client,
        request,
        &server,
        receiver,
        DataError::InvalidHandle,
    );
}
