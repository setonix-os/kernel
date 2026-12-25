// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded, all-or-nothing moves between two tables (RFC-0007 §8).

use super::{CapabilityTable, Handle, ObjectRef, Rights, SlotState, mem};
use crate::Generation;

/// Why an entire grant failed before either table changed. Source-specific
/// errors carry the zero-based request position for the caller's error report.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GrantError {
    /// There must be one to three moves.
    InvalidCount,
    /// A source slot can only be moved once.
    DuplicateSource,
    /// A source handle or its object is no longer live.
    InvalidHandle(usize),
    /// A source lacks the right to leave its table.
    NotTransferable(usize),
    /// An output would have more authority than its source.
    RightsNotSubset(usize),
    /// The receiving table cannot hold every requested grant.
    TableFull,
}

impl<O: ObjectRef, const N: usize> CapabilityTable<O, N> {
    /// Move one to three capabilities, reducing each to the requested rights
    /// before the recipient can use it. Return its handles in request order.
    /// No reference is cloned or re-minted. A source must hold `TRANSFER`,
    /// but the recipient need not receive it, or even `DUPLICATE`.
    ///
    /// The caller must authorise access to the receiving process and
    /// serialise this whole operation with object destruction. The table
    /// cannot enforce the process's pre-start window.
    ///
    /// # Errors
    ///
    /// On any [`GrantError`] both tables, including all slot generations
    /// and free-list links, are unchanged.
    pub fn grant<const D: usize, const K: usize>(
        &mut self,
        receiver: &mut CapabilityTable<O, D>,
        requests: [(Handle, Rights); K],
    ) -> Result<[Handle; K], GrantError> {
        if !(1..=3).contains(&K) {
            return Err(GrantError::InvalidCount);
        }
        let mut sources = [0; K];
        for (position, (index, (handle, rights))) in sources.iter_mut().zip(requests).enumerate() {
            let cap = self
                .resolve(handle)
                .map_err(|_| GrantError::InvalidHandle(position))?;
            if !cap.rights().contains(Rights::TRANSFER) {
                return Err(GrantError::NotTransferable(position));
            }
            if !rights.is_subset_of(cap.rights()) {
                return Err(GrantError::RightsNotSubset(position));
            }
            *index =
                usize::try_from(handle.index()).map_err(|_| GrantError::InvalidHandle(position))?;
        }
        let sources = self
            .slots
            .get_disjoint_mut(sources)
            .map_err(|_| GrantError::DuplicateSource)?;

        // Walk a copy of the allocation cursors. No slot has been unlinked
        // if a later request cannot be satisfied.
        let mut head = receiver.free_head;
        let mut unused = receiver.next_unused;
        let mut destinations = [0; K];
        let mut delivered = [Handle::new(0, Generation::FIRST); K];
        for (index, handle) in destinations.iter_mut().zip(&mut delivered) {
            let number = if let Some(recycled) = head {
                recycled
            } else {
                u32::try_from(unused).map_err(|_| GrantError::TableFull)?
            };
            *index = usize::try_from(number).map_err(|_| GrantError::TableFull)?;
            let slot = receiver.slots.get(*index).ok_or(GrantError::TableFull)?;
            let SlotState::Free { next_free } = slot.state else {
                return Err(GrantError::TableFull);
            };
            if head.is_some() {
                head = next_free;
            } else {
                unused += 1;
            }
            *handle = Handle::new(number, slot.generation);
        }
        let destinations = receiver
            .slots
            .get_disjoint_mut(destinations)
            .map_err(|_| GrantError::TableFull)?;

        // Commit. Both sets are exclusive and disjoint. Every source was
        // resolved above and every target is free. No more fallible work,
        // object callbacks, allocations or drops of object references.
        for ((source, target), (handle, rights)) in
            sources.into_iter().zip(destinations).zip(requests)
        {
            if let SlotState::Occupied(cap) = &mut source.state {
                cap.restrict(rights);
            }
            mem::swap(&mut source.state, &mut target.state);
            source.vacate(handle.index(), &mut self.free_head, &mut self.retired);
        }
        self.live -= K;
        receiver.live += K;
        receiver.free_head = head;
        receiver.next_unused = unused;
        Ok(delivered)
    }
}
