// SPDX-License-Identifier: GPL-3.0-or-later

//! AArch64 support: boot entry, console, core control.
//!
//! This module is one of the two trees `CLAUDE.md` designates for `unsafe`. The
//! workspace denies `unsafe_code`; the opt-in below is what makes the set of
//! designated modules greppable, and every block within still carries its own
//! `// SAFETY:` justification.
#![allow(unsafe_code)]

use setonix_memory::{FirmwareBytes, ReportedRam, fdt::ram_from_fdt};

mod exception;
mod uart;

// The boot stub and the exception vector table are assembled by LLVM as part
// of this crate rather than by an external assembler, so the toolchain stays
// exactly as pinned — no host `as` creeps into the build. boot.s installs the
// table into VBAR_EL1 before Rust runs; the table's stubs call into
// `exception::aarch64_exception`.
core::arch::global_asm!(include_str!("boot.s"));
core::arch::global_asm!(include_str!("vectors.s"));

/// The Rust entry point, called by `_start` in `boot.s` once there is a stack
/// and `.bss` has been zeroed.
///
/// The console needs no initialisation on QEMU's `virt` direct boot. The
/// kernel requests the firmware RAM report after greeting.
///
/// # Safety
///
/// Called exactly once, by the boot stub, on the boot core only. Never call it
/// from Rust.
#[unsafe(no_mangle)]
extern "C" fn rust_entry() -> ! {
    crate::kernel_main(read_boot_ram)
}

/// Writes a string to the PL011 console.
pub(super) fn console_write_str(s: &str) {
    uart::write_str(s);
}

const DTB_ADDRESS: usize = 0x4000_0000;
const DTB_WINDOW: usize = 0x20_0000;
const FDT_MAGIC: u32 = 0xd00d_feed;

struct VirtDtb;

impl FirmwareBytes for VirtDtb {
    fn len(&self) -> usize {
        DTB_WINDOW
    }

    fn byte(&self, offset: usize) -> Option<u8> {
        if offset >= DTB_WINDOW {
            return None;
        }
        // SAFETY: This window is QEMU virt RAM below the ELF. Translation
        // is off and the loader supplied this RAM before Rust entered.
        // The byte read is aligned and acquires no Rust reference.
        Some(unsafe { core::ptr::without_provenance::<u8>(DTB_ADDRESS + offset).read_volatile() })
    }
}

fn read_boot_ram() -> Option<ReportedRam> {
    let dtb = VirtDtb;
    let magic = u32::from_be_bytes(dtb.array(0)?);
    if magic != FDT_MAGIC {
        crate::console::kprintln!(
            "Missing device tree at {DTB_ADDRESS:#010x}. Found {magic:#010x}"
        );
        return None;
    }
    crate::console::kprintln!("DTB {magic:#010x} at {DTB_ADDRESS:#010x}");
    match ram_from_fdt(&dtb) {
        Ok(ram) => Some(ram),
        Err(error) => {
            crate::console::kprintln!("mm: invalid device-tree RAM report ({error:?})");
            None
        }
    }
}

/// Deliberately takes a synchronous exception, to prove the vector table and
/// reporter work end to end.
///
/// `brk #0` is the canonical choice: unconditional, undefined-behaviour-free,
/// and it arrives at the reporter as exception class 0x3C ("BRK instruction"),
/// which the boot self-test greps the console for. Compiled only under the
/// `provoke-exception` feature, which nothing enables by default.
#[cfg(feature = "provoke-exception")]
pub(super) fn provoke_exception() -> ! {
    // SAFETY: `brk #0` has no operands and no memory effects; its entire
    // purpose is to raise a synchronous exception, which the vector table
    // installed by boot.s routes to the never-returning reporter. `noreturn`
    // is sound because execution cannot proceed past a BRK whose handler
    // halts.
    unsafe {
        core::arch::asm!("brk #0", options(nomem, nostack, noreturn));
    }
}

/// Parks this core in a low-power wait state, permanently.
pub(super) fn halt() -> ! {
    loop {
        // SAFETY: `wfe` has no operands and no memory effects. It either waits
        // for an event or returns immediately; both are correct here, because
        // the loop simply issues it again. It is architecturally valid at every
        // exception level.
        unsafe {
            core::arch::asm!("wfe", options(nomem, nostack, preserves_flags));
        }
    }
}
