// SPDX-License-Identifier: GPL-3.0-or-later

//! Boot-only exercise of the proposed RFC-0007 §3 register convention.
//!
//! A fixed, trusted fragment runs up to the next trap. The kernel owns the
//! register snapshot and decides whether to resume it at a fixed continuation.
//! There is no loader, scheduler, process isolation or user memory access.

use crate::{arch, console::kprintln};

/// Words crossing the trap boundary, in the order the two assembly stubs use.
/// On return to userspace `number` carries the status in the result register.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct Registers {
    pub(crate) number: u64,
    pub(crate) handle: u64,
    pub(crate) tag: u64,
    pub(crate) words: [u64; 4],
    pub(crate) reply: u64,
    pub(crate) detail: u64,
}

/// These are the only places the diagnostic can enter userspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Invoke,
    Resume,
    Fault,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trap {
    Syscall,
    Fault,
}

const YIELD: u64 = 0;
pub(crate) const THREAD_EXIT: u64 = 11;
const OK: u64 = 0;
const INVALID_SYSCALL: u64 = 1;

/// With no other runnable thread, yielding resumes this one immediately.
/// Construct a fresh result so no input or kernel scratch leaks into unused
/// result registers.
fn dispatch(input: Registers) -> Option<Registers> {
    let status = match input.number {
        YIELD => OK,
        THREAD_EXIT => return None,
        _ => INVALID_SYSCALL,
    };
    Some(Registers {
        number: status,
        ..Registers::default()
    })
}

/// Start with distinct sentinels. Check the incoming arguments as well as
/// the echo the fragment sends back in its final `thread_exit` trap.
fn round_trip(number: u64, expected: u64) -> bool {
    let request = Registers {
        number,
        handle: 0x1111_1111_1111_1111,
        tag: 0x2222_2222_2222_2222,
        words: [
            0x3333_3333_3333_3333,
            0x4444_4444_4444_4444,
            0x5555_5555_5555_5555,
            0x6666_6666_6666_6666,
        ],
        reply: 0x7777_7777_7777_7777,
        detail: 0x8888_8888_8888_8888,
    };
    let (trap, regs) = arch::user_trap(&request, Entry::Invoke);
    if trap != Trap::Syscall || regs != request {
        return false;
    }
    let Some(response) = dispatch(regs) else {
        return false;
    };
    let exit = Registers {
        number: THREAD_EXIT,
        handle: expected,
        ..Registers::default()
    };
    let (trap, echoed) = arch::user_trap(&response, Entry::Resume);
    trap == Trap::Syscall && echoed == exit && dispatch(echoed).is_none()
}

pub(crate) fn run() {
    if round_trip(YIELD, OK)
        && arch::user_trap(&Registers::default(), Entry::Fault).0 == Trap::Fault
        // The low 32 bits alone would turn this unknown call into a yield.
        && round_trip(1 << 32, INVALID_SYSCALL)
    {
        kprintln!("syscall round trip: yield, user fault, invalid syscall, exit");
    } else {
        kprintln!("syscall self-test failed");
    }
}
