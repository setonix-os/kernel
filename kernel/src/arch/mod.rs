// SPDX-License-Identifier: GPL-3.0-or-later

//! The hardware-abstraction boundary.
//!
//! This module is the only place in the kernel that knows which architecture it
//! is being built for. Nothing above it may name one, and no `cfg(target_arch)`
//! belongs outside this tree — the whole point of both Tier-1 architectures
//! being first-class from day one is that the boundary is forced honest by use
//! rather than by intention (CONSTITUTION.md §6).
//!
//! The interface below is deliberately tiny. It grows one function at a time,
//! each added only when a caller above genuinely needs it, because a
//! hardware-abstraction layer designed ahead of its callers ends up shaped like
//! whichever architecture was written first.

#[cfg(target_arch = "aarch64")]
mod aarch64;
#[cfg(target_arch = "aarch64")]
use aarch64 as imp;

#[cfg(target_arch = "x86_64")]
mod x86_64;
#[cfg(target_arch = "x86_64")]
use x86_64 as imp;

/// Upper bound for candidate frames on the current direct-boot board.
pub(crate) const RAM_CEILING: u64 = imp::RAM_CEILING;

/// Physical base and byte length of the linked image, including the boot stack.
/// Only valid during direct boot, while link addresses equal physical addresses.
pub(crate) fn boot_image() -> Option<(u64, u64)> {
    // SAFETY: Both linker scripts bracket the loadable image with these
    // symbols. They mark boundaries only. Take their addresses without
    // forming references or reading bytes at the exclusive end.
    #[allow(unsafe_code, reason = "address-only linker symbols for the boot image")]
    unsafe extern "C" {
        static __kernel_start: [u8; 0];
        static __kernel_end: [u8; 0];
    }

    let start = (&raw const __kernel_start).addr();
    let end = (&raw const __kernel_end).addr();
    let length = end.checked_sub(start)?;
    Some((u64::try_from(start).ok()?, u64::try_from(length).ok()?))
}

/// Writes a string to the architecture's console device.
///
/// Blocks until the last byte has been accepted by the hardware. There is no
/// buffering and no locking: until there is a scheduler there is nothing to
/// serialise against, and a lock here would be a lock the panic handler could
/// deadlock on.
pub(crate) fn console_write_str(s: &str) {
    imp::console_write_str(s);
}

/// Attempt one raw byte for the boot diagnostic's Console capability.
/// A busy transmitter returns immediately without consuming the byte.
#[cfg(feature = "syscall-selftest")]
pub(crate) fn try_write_byte(byte: u8) -> bool {
    imp::try_write_byte(byte)
}

/// Stops this core permanently, in the lowest-power state available.
///
/// Used at the end of `kernel_main` and by the panic handler. Never returns and
/// never resumes — a core that reaches this is out of the system.
pub(crate) fn halt() -> ! {
    imp::halt()
}

/// Run one fixed userspace fragment up to its trap on the boot core.
/// The caller can choose a test case and register values only. All entry
/// points and the kernel stack are under the port's control.
#[cfg(feature = "syscall-selftest")]
pub(crate) fn user_trap(
    input: &crate::probe::Registers,
    entry: crate::probe::Entry,
) -> (crate::probe::Trap, crate::probe::Registers) {
    // Missing stores must be observable, even for registers the fragment
    // leaves unchanged. No sentinel or expected result is all ones.
    let mut output = crate::probe::Registers {
        number: u64::MAX,
        handle: u64::MAX,
        tag: u64::MAX,
        words: [u64::MAX; 4],
        reply: u64::MAX,
        detail: u64::MAX,
    };
    (imp::user_trap(input, entry, &mut output), output)
}

/// Deliberately takes a synchronous exception, so the boot self-test can prove
/// the exception reporter works end to end rather than trusting that it would.
///
/// Compiled only under the `provoke-exception` feature; nothing enables it by
/// default, and the ordinary boot path never calls it.
#[cfg(feature = "provoke-exception")]
pub(crate) fn provoke_exception() -> ! {
    imp::provoke_exception()
}
