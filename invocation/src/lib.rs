// SPDX-License-Identifier: GPL-3.0-or-later

//! Register-only dispatch for the trusted boot diagnostic (proposed RFC-0007).
//!
//! The caller lends its own table for one invocation. No user pointer, device
//! address, default console or other source of authority enters this interface.
//! This is kernel code. The eventual userspace ABI remains a separate decision.

#![cfg_attr(not(test), no_std)]

use setonix_capability::{CapabilityTable, Handle, ObjectRef, Rights};

/// Yield to another runnable thread, if any.
pub const YIELD: u64 = 0;
/// Invoke the object named by the handle.
pub const CALL: u64 = 3;
/// End the fragment without returning to it.
pub const THREAD_EXIT: u64 = 11;

/// The probe sends four words, even for a short write (method 1, RFC-0007 §11).
pub const WRITE_TAG: u64 = (1 << 16) | 4;

const INVALID_SYSCALL: u64 = 1;
const INVALID_ARGUMENT: u64 = 2;
const INVALID_HANDLE: u64 = 3;
const INSUFFICIENT_RIGHTS: u64 = 6;
const NO_BUFFER: u64 = 12;
const INVALID_METHOD: u64 = 13;

/// Words crossing the trap boundary, in the order the two assembly stubs use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Registers {
    /// Syscall number on entry, transport status on reply.
    pub number: u64,
    /// Invoked handle word.
    pub handle: u64,
    /// Message length, flags and method or result label.
    pub tag: u64,
    /// Physical message registers.
    pub words: [u64; 4],
    /// Reply-object handle, unused by this subset.
    pub reply: u64,
    /// Error location on return.
    pub detail: u64,
}

/// A console reference in the calling task's table.
pub trait Console: ObjectRef {
    /// Check readiness once. Accept one verbatim byte or return false
    /// without writing. Never wait, retry, or translate line endings.
    fn try_write_byte(&self, byte: u8) -> bool;
}

/// Handle one trap. A thread exit has no reply. With a single runnable
/// fragment a yield returns immediately. All replies clear unused words.
///
/// The caller must serialise the whole operation with object destruction.
/// The reference returned by `resolve` stays borrowed during the write.
#[must_use]
pub fn dispatch<C: Console, const N: usize>(
    request: Registers,
    table: &CapabilityTable<C, N>,
) -> Option<Registers> {
    match request.number {
        YIELD => Some(Registers::default()),
        THREAD_EXIT => None,
        CALL => Some(call(request, table)),
        _ => Some(error(INVALID_SYSCALL, 0)),
    }
}

fn error(number: u64, detail: u64) -> Registers {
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

fn call<C: Console, const N: usize>(
    request: Registers,
    table: &CapabilityTable<C, N>,
) -> Registers {
    let Some(cap) = Handle::from_word(request.handle).and_then(|h| table.resolve(h).ok()) else {
        // Until RFC-0007 increment 14 the table reports a destroyed object
        // and a stale slot alike. Both deny access.
        return error(INVALID_HANDLE, 0);
    };
    if !cap.rights().contains(Rights::WRITE) {
        return error(INSUFFICIENT_RIGHTS, 0);
    }

    // Bits 7–8 would move capabilities. Bits 9–15 are reserved on entry.
    let length = request.tag & 0x7f;
    if request.tag & 0xff80 != 0 || length > 64 {
        return error(INVALID_ARGUMENT, 8);
    }
    if length > 4 {
        return error(NO_BUFFER, 10);
    }
    if request.tag >> 16 != WRITE_TAG >> 16 {
        return method_error(INVALID_METHOD);
    }
    let [count, first, second, third] = request.words;
    if length != 4 || count > 24 {
        return method_error(INVALID_ARGUMENT);
    }

    // Pack the first byte into the low end of MR1. Stop at the first
    // busy indication, including when the device accepts no bytes.
    let mut accepted = 0;
    for byte in [first, second, third]
        .into_iter()
        .flat_map(u64::to_le_bytes)
    {
        if accepted == count || !cap.object().try_write_byte(byte) {
            break;
        }
        accepted += 1;
    }
    Registers {
        tag: 1, // Success, one result word.
        words: [accepted, 0, 0, 0],
        ..Registers::default()
    }
}
