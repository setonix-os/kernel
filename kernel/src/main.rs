// SPDX-License-Identifier: GPL-3.0-or-later

//! The Setonix microkernel.
//!
//! Mechanism, never policy. This file is the architecture-independent front door
//! and is expected to stay short: everything that knows about hardware lives
//! below [`arch`], and everything that decides anything will live in userspace.
//!
//! There is no `unsafe` in this file, and there should never be. The workspace
//! denies `unsafe_code`; the only modules that lift the denial are the ones
//! `CLAUDE.md` designates, and the full list can be recovered with
//! `git grep -nE '^[^/]*unsafe_code,' -- kernel/src/`.

#![no_std]
// The entry symbol comes from the architecture's boot path, not from a `main`
// that a runtime would call — there is no runtime.
#![no_main]

mod arch;
#[forbid(unsafe_code)]
mod console;
#[forbid(unsafe_code)]
mod panic;
#[cfg(feature = "syscall-selftest")]
#[forbid(unsafe_code)]
mod probe;

use setonix_memory::{FRAME_SIZE, ReportedRam, Reservations};

/// The kernel proper.
///
/// Entered from the architecture's boot path once there is a stack and `.bss` has
/// been zeroed. Never returns: when there is nothing left to do, the core halts.
///
/// Phase 1 will grow this into scheduler, IPC, capability table and MMU
/// initialisation. Today it proves the chain beneath it works, which is a
/// smaller claim but the one everything else rests on.
pub(crate) fn kernel_main(read_ram: impl FnOnce(&mut Reservations) -> Option<ReportedRam>) -> ! {
    console::greet();
    let mut reserved = Reservations::default();
    let Some(ram) = read_ram(&mut reserved) else {
        console::kprintln!("mm: no valid RAM report, halting");
        arch::halt();
    };
    for range in ram.ranges() {
        console::kprintln!("mm: {} bytes RAM at {:#x}", range.size(), range.base());
    }
    let Some(runs) = arch::boot_image()
        .and_then(|(base, size)| ram.frame_runs(&reserved, base, size, arch::RAM_CEILING))
    else {
        console::kprintln!("mm: kernel image outside RAM or reserved, halting");
        arch::halt();
    };
    console::kprintln!("mm: kernel image and boot stack in reported RAM");
    #[cfg(feature = "syscall-selftest")]
    let probe_runs = runs.clone();
    let frames = runs
        .map(|range| range.size() >> FRAME_SIZE.ilog2())
        .sum::<u64>();
    if frames == 0 {
        console::kprintln!("mm: no whole frames beyond kernel image, halting");
        arch::halt();
    }
    console::kprintln!("mm: {frames} candidate frames (4 KiB), none allocated");

    #[cfg(feature = "syscall-selftest")]
    probe::run(probe_runs, frames);

    // The exception self-test: greet first (proving the ordinary path), then
    // fault on purpose and let CI grep the console for the decoded report.
    // Nothing enables this feature by default.
    #[cfg(feature = "provoke-exception")]
    arch::provoke_exception();

    #[cfg(not(feature = "provoke-exception"))]
    arch::halt()
}
