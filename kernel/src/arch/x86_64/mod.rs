// SPDX-License-Identifier: GPL-3.0-or-later

//! x86_64 boot entry, console and core control for QEMU `q35`.
//!
//! The PVH entry stub selects long mode and the boot stack. This module
//! brings up the COM1 UART and the exception gates before entering the
//! shared kernel.
//!
//! Designated `unsafe` module: privileged instructions.
#![allow(unsafe_code)]

mod exception;
mod uart;

core::arch::global_asm!(include_str!("boot.s"));

/// The Rust entry point after the PVH stub enters long mode.
///
/// The boot-information argument carries the physical PVH pointer for later
/// memory discovery.
///
/// # Safety
///
/// The boot CPU calls this once, in ring 0 with interrupts masked, a boot
/// stack and an identity mapping.
#[unsafe(no_mangle)]
extern "C" fn rust_entry(_boot_info: u32) -> ! {
    uart::initialise();
    // SAFETY: The PVH stub calls this entry once on the boot CPU in long
    // mode, with a permanent boot stack, a kernel code segment and IRQs masked.
    unsafe { exception::initialise() };
    crate::kernel_main()
}

/// Writes a string to COM1.
pub(super) fn console_write_str(s: &str) {
    uart::write_str(s);
}

/// The initial PVH bootstrap leaves memory discovery for a later increment.
#[allow(clippy::missing_const_for_fn)] // The HAL hook performs I/O on AArch64.
pub(super) fn report_boot_info() {}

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
