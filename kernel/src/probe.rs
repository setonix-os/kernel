// SPDX-License-Identifier: GPL-3.0-or-later

//! Boot-only exercise of the proposed RFC-0007 §3 register convention.
//!
//! A fixed, trusted fragment runs up to the next trap. The kernel owns the
//! register snapshot and decides whether to resume it at a fixed continuation.
//! There is no loader, scheduler, process isolation or user memory access.

use crate::{arch, console::kprintln};
use core::cell::Cell;
use setonix_capability::{Capability, CapabilityTable, Generation, ObjectRef, Rights};
use setonix_invocation::{CALL, Console, WRITE_TAG, YIELD, dispatch};
pub(crate) use setonix_invocation::{Registers, THREAD_EXIT};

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

/// A dedicated endpoint for the test. Invalidating it leaves the kernel's
/// own boot diagnostics intact. Only the boot core changes its generation,
/// between calls. The counter catches even a denied attempt to poll the UART.
#[derive(Clone, Copy)]
struct Port<'a> {
    generation: &'a Cell<Generation>,
    attempts: &'a Cell<u32>,
}

impl ObjectRef for Port<'_> {
    fn current_generation(&self) -> Generation {
        self.generation.get()
    }
}

// Force one short write in the test even if the emulated UART is always
// ready. The dispatcher must report the accepted prefix exactly.
const BUSY_ON_ATTEMPT: u32 = 7;

impl Console for Port<'_> {
    fn try_write_byte(&self, byte: u8) -> bool {
        let attempt = self.attempts.get().saturating_add(1);
        self.attempts.set(attempt);
        attempt != BUSY_ON_ATTEMPT && arch::try_write_byte(byte)
    }
}

type Table<'a> = CapabilityTable<Port<'a>, 1>;

// Expected RFC-0007 §7 values, independent of the dispatcher under test.
const OK: u64 = 0;
const INVALID_SYSCALL: u64 = 1;
const INVALID_HANDLE: u64 = 3;
const INSUFFICIENT_RIGHTS: u64 = 6;

/// Dispatch only what came back from the fragment. It echoes the reply
/// in its exit trap, moving the status into the handle register.
fn exchange(request: Registers, table: &Table<'_>) -> Option<Registers> {
    let (trap, captured) = arch::user_trap(&request, Entry::Invoke);
    if trap != Trap::Syscall || captured != request {
        return None;
    }
    let response = dispatch(captured, table)?;
    let exit = Registers {
        number: THREAD_EXIT,
        handle: response.number,
        ..response
    };
    let (trap, echoed) = arch::user_trap(&response, Entry::Resume);
    (trap == Trap::Syscall && echoed == exit && dispatch(echoed, table).is_none())
        .then_some(response)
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
    exchange(request, &Table::new()) == Some(status(expected))
}

fn status(number: u64) -> Registers {
    Registers {
        number,
        ..Registers::default()
    }
}

/// Load the trusted fragment's input registers. MR0 is a byte count and
/// the low byte of MR1 is the first byte on the wire.
fn write_request(handle: u64, bytes: &[u8]) -> Option<Registers> {
    let mut payload = [0; 24];
    payload.get_mut(..bytes.len())?.copy_from_slice(bytes);
    let [first, second, third] = payload.as_chunks::<8>().0 else {
        return None;
    };
    Some(Registers {
        number: CALL,
        handle,
        tag: WRITE_TAG,
        words: [
            u64::try_from(bytes.len()).ok()?,
            u64::from_le_bytes(*first),
            u64::from_le_bytes(*second),
            u64::from_le_bytes(*third),
        ],
        ..Registers::default()
    })
}

/// The test harness restarts the fragment with any unsent suffix. Bound
/// the number of attempts even if a transmitter never becomes ready.
fn greeting(handle: u64, table: &Table<'_>) -> Option<()> {
    let mut remaining = b"[user] Kaya!\r\n".as_slice();
    for _ in 0..4096 {
        let reply = exchange(write_request(handle, remaining)?, table)?;
        let [accepted, ..] = reply.words;
        let expected = Registers {
            tag: 1,
            words: [accepted, 0, 0, 0],
            ..Registers::default()
        };
        if reply != expected {
            return None;
        }
        remaining = remaining.get(usize::try_from(accepted).ok()?..)?;
        if remaining.is_empty() {
            return Some(());
        }
    }
    None
}

fn console_grant() -> Option<()> {
    let generation = Cell::new(Generation::FIRST);
    let attempts = Cell::new(0);
    let port = Port {
        generation: &generation,
        attempts: &attempts,
    };
    let mut table = Table::new();
    let denied = |word, code, table: &Table<'_>| {
        let reply = exchange(write_request(word, b"!")?, table)?;
        (reply == status(code) && attempts.get() == 0).then_some(())
    };

    denied(0, INVALID_HANDLE, &table)?;
    let inert = table.insert(Capability::mint(port, Rights::NONE)).ok()?;
    denied(inert.to_word()?, INSUFFICIENT_RIGHTS, &table)?;
    // Close it here. No other table receives this capability.
    let _ = table.remove(inert).ok()?;

    // The slot now carries WRITE. Its previous word must stay powerless.
    let grant = table.insert(Capability::mint(port, Rights::WRITE)).ok()?;
    denied(inert.to_word()?, INVALID_HANDLE, &table)?;
    let word = grant.to_word()?;
    greeting(word, &table)?;
    if attempts.replace(0) <= BUSY_ON_ATTEMPT {
        return None;
    }

    // Retire this endpoint while leaving the slot occupied. A replay now
    // exercises the object generation check, independent of slot reuse.
    generation.set(generation.get().next()?);
    denied(word, INVALID_HANDLE, &table)
}

pub(crate) fn run() {
    if round_trip(YIELD, OK)
        && arch::user_trap(&Registers::default(), Entry::Fault).0 == Trap::Fault
        // The low 32 bits alone would turn this unknown call into a yield.
        && round_trip(1 << 32, INVALID_SYSCALL)
    {
        kprintln!("syscall round trip: yield, user fault, invalid syscall, exit");
        if console_grant().is_some() {
            kprintln!("console grant: denied, written, withdrawn");
        } else {
            kprintln!("console grant self-test failed");
        }
    } else {
        kprintln!("syscall self-test failed");
    }
}
