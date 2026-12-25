// SPDX-License-Identifier: GPL-3.0-or-later

//! Register-only dispatch for the trusted boot diagnostic (proposed RFC-0007).
//!
//! The caller lends its own table for one invocation. No user pointer, device
//! address, default console or other source of authority enters this interface.
//! This is kernel code. The eventual userspace ABI remains a separate decision.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod data;

use setonix_capability::{CapabilityError, CapabilityTable, Handle, ObjectRef, Rights};

/// Yield to another runnable thread, if any.
pub const YIELD: u64 = 0;
/// Invoke the object named by the handle.
pub const CALL: u64 = 3;
/// Create a handle in the same table with a subset of the source rights.
pub const CAP_DERIVE: u64 = 8;
/// Release a slot, including one whose object is already gone.
pub const CAP_CLOSE: u64 = 9;
/// Read the held rights without disclosing the type of the object.
pub const CAP_RIGHTS: u64 = 10;
/// End the fragment without returning to it.
pub const THREAD_EXIT: u64 = 11;

const WRITE_METHOD: u64 = 1;
const WRITE_WORDS: u64 = 4;

/// The probe sends four words, even for a short write (method 1, RFC-0007 §11).
pub const WRITE_TAG: u64 = (WRITE_METHOD << 16) + WRITE_WORDS;

const INVALID_SYSCALL: u64 = 1;
const INVALID_ARGUMENT: u64 = 2;
const INVALID_HANDLE: u64 = 3;
const INSUFFICIENT_RIGHTS: u64 = 6;
const TABLE_FULL: u64 = 7;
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
/// The three table operations take no message tag. Derivation takes rights
/// in MR0 and a reserved zero badge in MR1. Its result and the result of a
/// rights query occupy MR0 only (RFC-0007 §4).
#[must_use]
pub fn dispatch<C: Console, const N: usize>(
    request: Registers,
    table: &mut CapabilityTable<C, N>,
) -> Option<Registers> {
    match request.number {
        YIELD => Some(Registers::default()),
        THREAD_EXIT => None,
        CALL => Some(call(request, table)),
        CAP_DERIVE | CAP_CLOSE | CAP_RIGHTS => Some(capability(request, table)),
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

fn value(word: u64) -> Registers {
    Registers {
        words: [word, 0, 0, 0],
        ..Registers::default()
    }
}

fn capability<C: ObjectRef, const N: usize>(
    request: Registers,
    table: &mut CapabilityTable<C, N>,
) -> Registers {
    if request.tag != 0 {
        return error(INVALID_ARGUMENT, 8);
    }
    let Some(handle) = Handle::from_word(request.handle) else {
        return error(INVALID_HANDLE, 0);
    };
    match request.number {
        CAP_RIGHTS => table.resolve(handle).map_or_else(
            |_| error(INVALID_HANDLE, 0),
            |cap| value(u64::from(cap.rights().bits())),
        ),
        // Closing checks the slot generation only. Cleanup must remain
        // possible after endpoint destruction.
        CAP_CLOSE => table
            .remove(handle)
            .map_or_else(|_| error(INVALID_HANDLE, 0), |_closed| Registers::default()),
        CAP_DERIVE => derive(table, handle, request.words),
        _ => error(INVALID_SYSCALL, 0),
    }
}

fn derive<C: ObjectRef, const N: usize>(
    table: &mut CapabilityTable<C, N>,
    parent: Handle,
    [bits, badge, ..]: [u64; 4],
) -> Registers {
    // Reconstruct only named rights. Comparing the complete register
    // rejects unknown bits, including those above the in-kernel width.
    let mut requested = Rights::NONE;
    for right in [
        Rights::DUPLICATE,
        Rights::TRANSFER,
        Rights::READ,
        Rights::WRITE,
        Rights::REVOKE,
    ] {
        if bits & u64::from(right.bits()) != 0 {
            requested = requested.union(right);
        }
    }
    if bits != u64::from(requested.bits()) {
        return error(INVALID_ARGUMENT, 1);
    }
    if badge != 0 {
        return error(INVALID_ARGUMENT, 2);
    }

    match table.derive(parent, requested) {
        Ok(child) => {
            // The table bounds both fields at mint time. Even if that
            // invariant changes, never leave an unnameable grant behind.
            if let Some(word) = child.to_word() {
                return value(word);
            }
            drop(table.remove(child));
            error(TABLE_FULL, 0)
        }
        Err(CapabilityError::NotDuplicable | CapabilityError::RightsNotSubset) => {
            error(INSUFFICIENT_RIGHTS, 0)
        }
        Err(CapabilityError::TableFull) => error(TABLE_FULL, 0),
        Err(_) => error(INVALID_HANDLE, 0),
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
    if request.tag >> 16 != WRITE_METHOD {
        return method_error(INVALID_METHOD);
    }
    let [count, first, second, third] = request.words;
    if length != WRITE_WORDS || count > 24 {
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
