// SPDX-License-Identifier: GPL-3.0-or-later

//! Boot-only exercise of the proposed RFC-0007 §3 register convention.
//!
//! A fixed, trusted fragment runs up to the next trap. The kernel owns the
//! register snapshot and decides whether to resume it at a fixed continuation.
//! Only the fixed permission tests attempt data accesses in user mode.
//! There is no loader, scheduler or per-process address space.

use crate::{arch, console::kprintln};
mod data;
use core::cell::Cell;
use setonix_capability::{Capability, CapabilityTable, Generation, GrantError, ObjectRef, Rights};
use setonix_invocation::{
    CALL, CAP_CLOSE, CAP_DERIVE, CAP_RIGHTS, Console, WRITE_TAG, YIELD, dispatch,
};
pub(crate) use setonix_invocation::{Registers, THREAD_EXIT};
use setonix_memory::{FRAME_SIZE, FrameRuns};

/// These are the only places the diagnostic can enter userspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Invoke,
    Resume,
    Fault,
    ReadGuard,
    WriteGuard,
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

type Table<'a> = CapabilityTable<Port<'a>, 2>;

// Expected RFC-0007 §7 values, independent of the dispatcher under test.
const OK: u64 = 0;
const INVALID_SYSCALL: u64 = 1;
const INVALID_HANDLE: u64 = 3;
const INSUFFICIENT_RIGHTS: u64 = 6;

/// Dispatch only what came back from the fragment. It echoes the reply
/// in its exit trap, moving the status into the handle register.
fn exchange(request: Registers, table: &mut Table<'_>) -> Option<Registers> {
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

/// Distinct words make dropped stores, swaps and truncation observable.
const fn sentinels(number: u64) -> Registers {
    Registers {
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
    }
}

/// Check the incoming arguments and the fragment's final `thread_exit` echo.
fn round_trip(number: u64, expected: u64) -> bool {
    exchange(sentinels(number), &mut Table::new()) == Some(status(expected))
}

/// None of the three faulting instructions modifies an ABI word. The
/// kernel must recover all nine, including the full-width syscall number.
fn fault_round_trip(entry: Entry) -> bool {
    let input = sentinels(0x9999_9999_9999_9999);
    arch::user_trap(&input, entry) == (Trap::Fault, input)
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
fn greeting(handle: u64, table: &mut Table<'_>) -> Option<()> {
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

fn cap_request(number: u64, handle: u64, rights: Rights) -> Registers {
    Registers {
        number,
        handle,
        words: [u64::from(rights.bits()), 0, 0, 0],
        ..Registers::default()
    }
}

fn close(word: u64, table: &mut Table<'_>) -> Option<()> {
    let response = exchange(cap_request(CAP_CLOSE, word, Rights::NONE), table)?;
    (response == status(OK)).then_some(())
}

/// The test first holds a duplicable grant. It cannot add READ. Once it
/// has derived a plain writer and closed the source it cannot copy again.
fn restrict_writer(parent: u64, table: &mut Table<'_>) -> Option<u64> {
    let widen = cap_request(CAP_DERIVE, parent, Rights::WRITE.union(Rights::READ));
    if exchange(widen, table)? != status(INSUFFICIENT_RIGHTS) {
        return None;
    }
    let child = exchange(cap_request(CAP_DERIVE, parent, Rights::WRITE), table)?;
    let [word, ..] = child.words;
    let expected = Registers {
        words: [word, 0, 0, 0],
        ..Registers::default()
    };
    if word == 0 || child != expected {
        return None;
    }
    close(parent, table)?;
    let rights = exchange(cap_request(CAP_RIGHTS, word, Rights::NONE), table)?;
    let writer = Registers {
        words: [u64::from(Rights::WRITE.bits()), 0, 0, 0],
        ..Registers::default()
    };
    let copy = cap_request(CAP_DERIVE, word, Rights::WRITE);
    (rights == writer && exchange(copy, table)? == status(INSUFFICIENT_RIGHTS)).then_some(word)
}

fn console_grant() -> Option<()> {
    let generation = Cell::new(Generation::FIRST);
    let attempts = Cell::new(0);
    let port = Port {
        generation: &generation,
        attempts: &attempts,
    };
    let mut table = Table::new();
    let denied = |word, code, table: &mut Table<'_>| {
        let reply = exchange(write_request(word, b"!")?, table)?;
        (reply == status(code) && attempts.get() == 0).then_some(())
    };

    denied(0, INVALID_HANDLE, &mut table)?;
    let inert = table
        .insert(Capability::mint(port, Rights::NONE))
        .ok()?
        .to_word()?;
    denied(inert, INSUFFICIENT_RIGHTS, &mut table)?;
    close(inert, &mut table)?;

    // The slot now carries WRITE. Its previous word must stay powerless.
    let rights = Rights::WRITE.union(Rights::DUPLICATE);
    let mut sender = Table::new();
    let outgoing = sender
        .insert(Capability::mint(port, rights.union(Rights::TRANSFER)))
        .ok()?;
    let [incoming] = sender.grant(&mut table, [(outgoing, rights)]).ok()?;
    // The sender needed TRANSFER to make the grant. It must already be
    // absent at the first opportunity for the receiver to send it on.
    if !sender.is_empty()
        || table.grant(&mut sender, [(incoming, Rights::WRITE)])
            != Err(GrantError::NotTransferable(0))
    {
        return None;
    }
    let parent = incoming.to_word()?;
    denied(inert, INVALID_HANDLE, &mut table)?;
    let word = restrict_writer(parent, &mut table)?;
    denied(parent, INVALID_HANDLE, &mut table)?;
    greeting(word, &mut table)?;
    if attempts.replace(0) <= BUSY_ON_ATTEMPT {
        return None;
    }

    // Retire this endpoint while leaving the slot occupied. A replay now
    // exercises the object generation check, independent of slot reuse.
    generation.set(generation.get().next()?);
    denied(word, INVALID_HANDLE, &mut table)?;
    close(word, &mut table)?;
    table.is_empty().then_some(())
}

// A 512 MiB board needs at most 2,048 words at one bit per 4 KiB frame.
// The scratch bitmap lives inside the already excluded kernel stack and
// goes away before entry to userspace. No candidate frame is accessed.
#[inline(never)]
fn check_bitmap(runs: FrameRuns<'_>, frames: u64) -> Option<()> {
    let expected = runs.clone().next()?.base();
    let mut scratch = [0; 2048];
    let bitmap = runs.bitmap(&mut scratch)?;
    let first = bitmap.reserve(1, 1)?;
    let range = first.range();
    let second = bitmap.reserve(1, 1);
    if range.base() != expected
        || range.size() != FRAME_SIZE
        || second.is_some() != (frames > 1)
        || second.as_ref().is_some_and(|lease| lease.range() == range)
    {
        return None;
    }
    first.release();
    let reused = bitmap.reserve(1, 1)?;
    if reused.range() != range {
        return None;
    }
    reused.release();
    if let Some(other) = second {
        other.release();
    }
    Some(())
}

pub(crate) fn run(runs: FrameRuns<'_>, frames: u64) {
    if check_bitmap(runs, frames).is_none() {
        kprintln!("frame bitmap self-test failed");
        arch::halt();
    }
    kprintln!("frame bitmap: reserved, released, reused");
    // Controlled permission faults must return through the expected user
    // vector before any test message is accepted. The ports validate the
    // faulting instruction, access type, privilege and sentinel address.
    for entry in [Entry::ReadGuard, Entry::WriteGuard] {
        if !fault_round_trip(entry) {
            kprintln!("page permission self-test failed");
            arch::halt();
        }
    }
    kprintln!("page permissions: privileged read and user write denied");
    if round_trip(YIELD, OK)
        && fault_round_trip(Entry::Fault)
        // The low 32 bits alone would turn this unknown call into a yield.
        && round_trip(1 << 32, INVALID_SYSCALL)
        && data::round_trip().is_some()
    {
        kprintln!("syscall round trip: yield, user fault, invalid syscall, exit");
        kprintln!("trap registers: clean entry, clean reply, fault words preserved");
        if console_grant().is_some() {
            kprintln!("console grant: denied, written, withdrawn");
        } else {
            kprintln!("console grant self-test failed");
        }
    } else {
        kprintln!("syscall self-test failed");
    }
}
