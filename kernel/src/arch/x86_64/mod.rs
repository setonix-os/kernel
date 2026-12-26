// SPDX-License-Identifier: GPL-3.0-or-later

//! x86_64 boot entry, console and core control for QEMU `q35`.
//!
//! The PVH entry stub selects long mode and the boot stack. This module
//! brings up the COM1 UART and the exception gates before entering the
//! shared kernel.
//!
//! Designated `unsafe` module: privileged instructions.
#![allow(
    unsafe_code,
    reason = "boot entry, port I/O and privileged instructions"
)]

mod exception;
mod pvh;
mod uart;

// QEMU q35 with the 512 MiB configuration in xtask.
pub(super) const RAM_CEILING: u64 = 0x2000_0000;

#[cfg(not(feature = "syscall-selftest"))]
core::arch::global_asm!(include_str!("boot.s"), probe = const 0);

#[cfg(feature = "syscall-selftest")]
use crate::probe::{Entry, Registers, Trap};

#[cfg(feature = "syscall-selftest")]
core::arch::global_asm!(
    include_str!("boot.s"),
    include_str!("probe.s"),
    probe = const 1,
    thread_exit = const crate::probe::THREAD_EXIT,
    number = const core::mem::offset_of!(Registers, number),
    handle = const core::mem::offset_of!(Registers, handle),
    tag = const core::mem::offset_of!(Registers, tag),
    words = const core::mem::offset_of!(Registers, words),
    reply = const core::mem::offset_of!(Registers, reply),
    detail = const core::mem::offset_of!(Registers, detail),
);

/// Enter only the built-in ring 3 page and check the exact trap site.
#[cfg(feature = "syscall-selftest")]
pub(super) fn user_trap(input: &Registers, entry: Entry, output: &mut Registers) -> Trap {
    // SAFETY: probe.s defines these permanent labels and the SysV entry.
    unsafe extern "C" {
        static x86_invoke: u8;
        static x86_resume: u8;
        static x86_exited: u8;
        static x86_verify_words: u8;
        static x86_fault: u8;
        static x86_read_guard: u8;
        static x86_write_guard: u8;
        fn x86_enter(
            input: &Registers,
            pc: *const u8,
            expected: *const u8,
            output: &mut Registers,
        ) -> bool;
    }

    let (pc, expected) = match entry {
        Entry::Invoke => (&raw const x86_invoke, &raw const x86_resume),
        Entry::Resume => (&raw const x86_resume, &raw const x86_exited),
        Entry::Fault => {
            exception::check_user_reports();
            (&raw const x86_verify_words, &raw const x86_fault)
        }
        Entry::ReadGuard => (&raw const x86_read_guard, &raw const x86_read_guard),
        Entry::WriteGuard => (&raw const x86_write_guard, &raw const x86_write_guard),
    };
    // SAFETY: Only the masked boot CPU runs this non-reentrant test after
    // installing the probe tables and IDT. Both PCs name fixed instructions.
    // The exclusive output borrow lasts until the stub restores our stack.
    let fault = unsafe { x86_enter(input, pc, expected, output) };
    if fault { Trap::Fault } else { Trap::Syscall }
}

/// The Rust entry point after the PVH stub enters long mode.
///
/// The boot-information argument carries the physical PVH pointer.
///
/// # Safety
///
/// The boot CPU calls this once, in ring 0 with interrupts masked, a boot
/// stack and an identity mapping.
#[unsafe(no_mangle)]
extern "C" fn rust_entry(boot_info: u32) -> ! {
    uart::initialise();
    // SAFETY: The PVH stub calls this entry once on the boot CPU in long
    // mode, with a permanent boot stack, a kernel code segment and IRQs masked.
    unsafe { exception::initialise() };
    // The PVH reader already rejects every non-RAM entry touching RAM.
    crate::kernel_main(|_| pvh::read_boot_ram(boot_info))
}

/// Writes a string to COM1.
pub(super) fn console_write_str(s: &str) {
    uart::write_str(s);
}

#[cfg(feature = "syscall-selftest")]
pub(super) fn try_write_byte(byte: u8) -> bool {
    uart::try_write_byte(byte)
}

/// Deliberately takes an exception — the x86_64 half of the HAL surface.
///
/// `ud2` raises invalid opcode, which the boot IDT routes to the terminal
/// exception reporter.
#[cfg(feature = "provoke-exception")]
pub(super) fn provoke_exception() -> ! {
    // SAFETY: `ud2` has no operands and no memory effects; it raises invalid
    // opcode unconditionally, so execution cannot proceed past it and
    // `noreturn` is sound.
    unsafe {
        core::arch::asm!("ud2", options(nomem, nostack, noreturn));
    }
}

/// Parks this core in a low-power halt state, permanently.
pub(super) fn halt() -> ! {
    loop {
        // SAFETY: `hlt` has no operands and no memory effects. It halts until an
        // interrupt arrives; since none are enabled, and since the loop reissues
        // it regardless, the core stops here for good. Requires ring 0, which is
        // where the image starts.
        unsafe {
            core::arch::asm!("hlt", options(nomem, nostack, preserves_flags));
        }
    }
}
