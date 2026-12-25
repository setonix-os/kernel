// SPDX-License-Identifier: GPL-3.0-or-later

//! All-or-nothing moves between two capability tables.

#![expect(
    clippy::expect_used,
    reason = "invalid grant fixtures must fail the test"
)]

use super::SlotState;
use crate::GrantError::{
    DuplicateSource, InvalidCount, InvalidHandle, NotTransferable, RightsNotSubset, TableFull,
};
use crate::test_support::TestObject;
use crate::{
    Capability, CapabilityError, CapabilityTable, Generation, GrantError, Handle,
    MAX_SLOT_GENERATION, ObjectRef, Rights,
};

type Table<const N: usize> = CapabilityTable<TestObject, N>;

fn insert<const N: usize>(table: &mut Table<N>, id: u32, rights: Rights) -> Handle {
    table
        .insert(Capability::mint(TestObject::new(id), rights))
        .expect("room in the test table")
}

// A failed move must preserve even the generations and order of future handles.
#[derive(Debug, PartialEq, Eq)]
enum Entry {
    Free(Option<u32>),
    Occupied(u32, Rights, Generation, Generation),
    Retired,
}

#[derive(Debug, PartialEq, Eq)]
struct Snapshot<const N: usize> {
    slots: [(Generation, Entry); N],
    free_head: Option<u32>,
    next_unused: usize,
    live: usize,
    retired: usize,
}

fn snapshot<const N: usize>(table: &Table<N>) -> Snapshot<N> {
    let slots = table.slots.each_ref().map(|slot| {
        let entry = match &slot.state {
            SlotState::Free { next_free } => Entry::Free(*next_free),
            SlotState::Occupied(cap) => Entry::Occupied(
                cap.object().id(),
                cap.rights(),
                cap.generation(),
                cap.object().current_generation(),
            ),
            SlotState::Retired => Entry::Retired,
        };
        (slot.generation, entry)
    });
    Snapshot {
        slots,
        free_head: table.free_head,
        next_unused: table.next_unused,
        live: table.live,
        retired: table.retired,
    }
}

#[track_caller]
fn rejected<const S: usize, const R: usize, const K: usize>(
    source: &mut Table<S>,
    receiver: &mut Table<R>,
    requests: [(Handle, Rights); K],
    error: GrantError,
) {
    let before = (snapshot(source), snapshot(receiver));
    assert_eq!(source.grant(receiver, requests), Err(error));
    assert_eq!((snapshot(source), snapshot(receiver)), before);
}

#[test]
fn three_moves_preserve_request_order_and_only_the_requested_rights() {
    let mut source = Table::<3>::new();
    let mut receiver = Table::<4>::new();
    let neighbour = insert(&mut receiver, 9, Rights::ALL);
    let read = Rights::TRANSFER.union(Rights::READ);
    let first = (insert(&mut source, 1, read), Rights::READ);
    let second = (insert(&mut source, 2, Rights::ALL), Rights::WRITE);
    let third = (insert(&mut source, 3, Rights::TRANSFER), Rights::NONE);
    let batch = [third, first, second];
    let delivered = source.grant(&mut receiver, batch).expect("exact fit");
    assert_eq!(source.free_slots(), 3);
    assert_eq!(receiver.len(), 4);
    let untouched = receiver.resolve(neighbour).expect("neighbour");
    assert_eq!(untouched.object().id(), 9);
    for ((handle, (old, rights)), id) in delivered.into_iter().zip(batch).zip([3, 1, 2]) {
        assert_eq!(source.resolve(old).err(), Some(CapabilityError::Empty));
        let cap = receiver.resolve(handle).expect("delivered");
        assert_eq!((cap.object().id(), cap.rights()), (id, rights));
        let onward = [(handle, rights)];
        rejected(&mut receiver, &mut source, onward, NotTransferable(0));
    }
}

#[test]
fn grant_retires_the_last_source_generation_and_reuses_the_receivers_slot() {
    let mut source = Table::<1>::new();
    source.slots.first_mut().expect("one slot").generation = MAX_SLOT_GENERATION;
    let outgoing = insert(&mut source, 1, Rights::TRANSFER);
    let object = source.resolve(outgoing).expect("live").object().clone();
    let mut receiver = Table::<1>::new();
    let old = insert(&mut receiver, 2, Rights::ALL);
    drop(receiver.remove(old).expect("live"));
    let batch = [(outgoing, Rights::TRANSFER)];
    let [new] = source.grant(&mut receiver, batch).expect("one slot");
    assert_eq!((source.len(), source.free_slots()), (0, 0));
    let stale = Some(CapabilityError::StaleGeneration);
    assert_eq!(source.resolve(outgoing).err(), stale);
    assert_eq!(receiver.resolve(old).err(), stale);
    assert_eq!(Some(new.generation()), old.generation().next());
    let cap = receiver.resolve(new).expect("live");
    assert_eq!(cap.generation(), Generation::FIRST);
    assert_eq!(cap.rights(), Rights::TRANSFER);
    object.destroy();
    assert_eq!(receiver.resolve(new).err(), stale);
}

#[test]
fn invalid_counts_and_non_adjacent_duplicates_move_nothing() {
    let mut source = Table::<4>::new();
    let mut receiver = Table::<4>::new();
    let requests = [1, 2, 3, 4].map(|id| (insert(&mut source, id, Rights::ALL), Rights::READ));
    let [first, second, ..] = requests;
    rejected(&mut source, &mut receiver, [], InvalidCount);
    rejected(&mut source, &mut receiver, requests, InvalidCount);
    let repeated = [first, second, (first.0, Rights::WRITE)];
    rejected(&mut source, &mut receiver, repeated, DuplicateSource);
}

#[test]
fn a_bad_last_request_preserves_both_tables() {
    let mut source = Table::<5>::new();
    let mut receiver = Table::<4>::new();
    let first = (insert(&mut source, 1, Rights::ALL), Rights::WRITE);
    let second = (insert(&mut source, 2, Rights::TRANSFER), Rights::NONE);
    let old = insert(&mut source, 3, Rights::ALL);
    drop(source.remove(old).expect("live"));
    let limited = insert(&mut source, 4, Rights::TRANSFER);
    let fixed = insert(&mut source, 5, Rights::DUPLICATE);
    let stale = insert(&mut source, 6, Rights::ALL);
    source.resolve(stale).expect("live").object().destroy();
    let recycled = insert(&mut receiver, 7, Rights::ALL);
    let _neighbour = insert(&mut receiver, 8, Rights::ALL);
    drop(receiver.remove(recycled).expect("live"));
    let outside = Handle::new(5, Generation::FIRST);
    for (last, error) in [
        ((outside, Rights::NONE), InvalidHandle(2)),
        ((old, Rights::NONE), InvalidHandle(2)),
        ((stale, Rights::NONE), InvalidHandle(2)),
        ((fixed, Rights::NONE), NotTransferable(2)),
        ((limited, Rights::READ), RightsNotSubset(2)),
    ] {
        rejected(&mut source, &mut receiver, [first, second, last], error);
    }
    let [next, fresh] = source.grant(&mut receiver, [first, second]).expect("retry");
    assert_eq!(next.index(), recycled.index());
    assert_eq!(Some(next.generation()), recycled.generation().next());
    assert_eq!(fresh, Handle::new(2, Generation::FIRST));
    for id in [9, 10] {
        let reused = insert(&mut source, id, Rights::ALL);
        assert_eq!(Some(reused.generation()), Generation::FIRST.next());
        let old = Handle::new(reused.index(), Generation::FIRST);
        assert_eq!(
            source.resolve(old).err(),
            Some(CapabilityError::StaleGeneration)
        );
    }
}

#[test]
fn a_partial_batch_leaves_the_rest_of_the_free_list_reachable() {
    let mut source = Table::<1>::new();
    let mut target = Table::<2>::new();
    let first = insert(&mut target, 1, Rights::NONE);
    let second = insert(&mut target, 2, Rights::NONE);
    drop(target.remove(first).expect("live"));
    drop(target.remove(second).expect("live"));
    let outgoing = insert(&mut source, 3, Rights::TRANSFER);
    let [moved] = source
        .grant(&mut target, [(outgoing, Rights::NONE)])
        .expect("room");
    assert_eq!(moved.index(), second.index());
    let reused = insert(&mut target, 4, Rights::ALL);
    assert_eq!(reused.index(), first.index());
    assert_eq!(Some(reused.generation()), first.generation().next());
    assert_eq!(target.free_slots(), 0);
}

#[test]
fn occupied_and_retired_slots_cannot_receive_a_grant() {
    let mut source = Table::<2>::new();
    let batch = [1, 2].map(|id| (insert(&mut source, id, Rights::ALL), Rights::ALL));
    let mut receiver = Table::<2>::new();
    receiver.slots.first_mut().expect("slot zero").generation = MAX_SLOT_GENERATION;
    let aged = insert(&mut receiver, 3, Rights::ALL);
    let other = insert(&mut receiver, 4, Rights::ALL);
    rejected(&mut source, &mut receiver, batch, TableFull);
    drop(receiver.remove(aged).expect("last generation retires"));
    drop(receiver.remove(other).expect("one slot recycles"));
    rejected(&mut source, &mut receiver, batch, TableFull);
}
