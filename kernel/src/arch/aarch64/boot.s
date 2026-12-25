// SPDX-License-Identifier: GPL-3.0-or-later
//
// AArch64 boot stub — the first Setonix instructions to execute.
//
// Assembly is the one place the constitution allows outside Rust, and it is kept
// to the minimum its Language clause allows; this file is the boot path. Every
// instruction here should be checked against the Arm Architecture Reference Manual
// by the reviewer before it merges — §5.3 delegates the writing of the kernel core, not
// the understanding of it, and this file is the least forgiving in the tree.
//
// Entry state on QEMU 'virt':
//   - The device tree is at the start of RAM, 0x4000_0000. The image is loaded
//     at 0x4020_0000 and entered at _start with the MMU and caches off and
//     interrupts masked.
//   - QEMU's loader enters at EL1 by default or at EL2 with virtualization=on.
//     Both paths install the stack and vectors at EL1. Entry at EL3 parks
//     before touching EL1 state.
//   - If the loader enters secondary cores, cores with nonzero MPIDR_EL1.Aff0
//     park before using the boot stack.
//
// Register discipline: x1 and x2 are scratch. Nothing is expected on entry and
// nothing is returned, because rust_entry is declared to never return.
//
// Symbol addresses use adrp/add rather than a literal pool, so that the stub is
// position-independent with respect to the linker's placement and assembles
// under LLVM's integrated assembler without relying on GNU-only syntax.

.section .text.boot,"ax"
.globl _start

// Cortex-A72 Technical Reference Manual, table 4-44. Keep the required bits
// set while entering EL1 with the MMU and caches off in little-endian mode.
.equ SCTLR_EL1_BOOT, (3 << 28) | (3 << 22) | (1 << 20) | (1 << 11)

_start:
    mrs     x2, CurrentEL
    cmp     x2, #(1 << 2)
    b.eq    .Lprimary_check
    cmp     x2, #(2 << 2)
    b.ne    .Lpark

.Lprimary_check:
    // Park every core but the first.
    mrs     x1, mpidr_el1
    and     x1, x1, #0xff
    cbnz    x1, .Lpark

    cmp     x2, #(1 << 2)
    b.eq    .Lel1

    // Drop to AArch64 EL1 with stage-2 translation and EL2 routing disabled.
    mov     x1, #(1 << 31)         // HCR_EL2.RW
    msr     hcr_el2, x1
    movz    x1, #(SCTLR_EL1_BOOT & 0xffff)
    movk    x1, #(SCTLR_EL1_BOOT >> 16), lsl #16
    msr     sctlr_el1, x1

    // ERET resumes at EL1h with DAIF masked so the stack can be set up first.
    mov     x1, #0x3c5
    msr     spsr_el2, x1
    adr     x1, .Lel1
    msr     elr_el2, x1
    eret

.Lel1:
    msr     spsel, #1

    // Install the boot stack before touching memory that could need one.
    adrp    x1, __stack_top
    add     x1, x1, :lo12:__stack_top
    mov     sp, x1

    // Zero .bss. Rust assumes statics start zeroed; nothing else does this.
    adrp    x1, __bss_start
    add     x1, x1, :lo12:__bss_start
    adrp    x2, __bss_end
    add     x2, x2, :lo12:__bss_end
.Lzero_bss:
    cmp     x1, x2
    b.hs    .Lbss_zeroed
    str     xzr, [x1], #8
    b       .Lzero_bss
.Lbss_zeroed:

    // Install the exception vector table before entering Rust, so that even
    // the first Rust instruction faults diagnosably instead of vectoring to
    // address zero. VBAR_EL1 requires 2 KiB alignment; vectors.s guarantees it.
    // The isb orders the write before any instruction that could fault.
    adrp    x1, __vectors
    add     x1, x1, :lo12:__vectors
    msr     vbar_el1, x1
    isb

    // Into Rust. The architecture-specific entry shim calls the kernel proper.
    bl      rust_entry

    // rust_entry is `-> !`, so reaching here means something is badly wrong.
    // Halt rather than fall into whatever follows in memory.
.Lhang:
    wfe
    b       .Lhang

.Lpark:
    wfe
    b       .Lpark
