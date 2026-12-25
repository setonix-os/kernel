// SPDX-License-Identifier: GPL-3.0-or-later

//! The caller gets one WRITE grant to an endpoint and no Console grant.

use super::{CALL, Entry, Registers, THREAD_EXIT, Trap, arch};
use core::cell::Cell;
use setonix_capability::{Capability, CapabilityTable, Generation, ObjectRef, Rights};
use setonix_invocation::data::{DataError, Endpoint, exchange};

struct Port(Cell<Generation>);

impl ObjectRef for &Port {
    fn current_generation(&self) -> Generation {
        self.0.get()
    }
}

impl Endpoint for &Port {
    fn same_endpoint(&self, other: &Self) -> bool {
        core::ptr::eq(*self, *other)
    }
}

/// A real trap from the caller, a synchronous local service, and a real
/// reply echo. No host pointer or attachment is part of the transfer.
pub(super) fn round_trip() -> Option<()> {
    let port = Port(Cell::new(Generation::FIRST));
    let mut caller = CapabilityTable::<_, 1>::new();
    let mut server = CapabilityTable::<_, 1>::new();
    let tx = caller.insert(Capability::mint(&port, Rights::WRITE)).ok()?;
    let rx = server.insert(Capability::mint(&port, Rights::READ)).ok()?;
    let request = Registers {
        number: CALL,
        handle: tx.to_word()?,
        tag: 1,
        words: [41, 5, 6, 7],
        ..Registers::default()
    };
    let (trap, captured) = arch::user_trap(&request, Entry::Invoke);
    if trap != Trap::Syscall || captured != request {
        return None;
    }
    let reply = exchange(&caller, captured, &server, rx, |input| {
        let clean = Registers {
            tag: 1,
            words: [41, 0, 0, 0],
            ..Registers::default()
        };
        if input == clean {
            Registers {
                tag: 1,
                words: [42, 3, 4, 5],
                ..Registers::default()
            }
        } else {
            Registers::default()
        }
    })
    .ok()?;
    let (trap, echoed) = arch::user_trap(&reply, Entry::Resume);
    let expected = Registers {
        number: THREAD_EXIT,
        tag: 1,
        words: [42, 0, 0, 0],
        ..Registers::default()
    };
    if trap != Trap::Syscall || echoed != expected {
        return None;
    }
    // Attachment checks must happen before the service sees the request.
    let attached = Registers {
        tag: 1 << 7,
        ..request
    };
    let mut reached_service = false;
    let refused = exchange(&caller, attached, &server, rx, |_| {
        reached_service = true;
        Registers::default()
    });
    (refused == Err(DataError::NoBuffer)
        && !reached_service
        && exchange(&caller, request, &server, rx, |_| attached) == Err(DataError::NoBuffer))
    .then_some(())
}
