// SPDX-License-Identifier: GPL-3.0-or-later
//
// RFC-0007 §18, increment 3. This single-core boot test relies on the entire
// EL0 program being the four trusted instructions below. No memory isolation
// exists yet. The kernel alone chooses each entry PC and its expected trap.

.section .text.probe, "ax"
.balign 4

// AAPCS64: x0 points to the input, x1 selects the entry, x2 points to the
// separate output snapshot.
// Returns w0 = 1 for SVC, 0 for UDF. Clobbers x0–x17 and NZCV. The boot
// core runs on SP_EL1 with DAIF masked and FP/SIMD disabled throughout EL1.
.globl aarch64_user_trap
.type aarch64_user_trap, %function
aarch64_user_trap:
    // Keep the kernel continuation and its data pointer out of EL0.
    stp     x18, x19, [sp, #-160]!
    stp     x20, x21, [sp, #16]
    stp     x22, x23, [sp, #32]
    stp     x24, x25, [sp, #48]
    stp     x26, x27, [sp, #64]
    stp     x28, x29, [sp, #80]
    stp     x30, x2, [sp, #96]
    mrs     x2, sp_el0
    mrs     x3, tpidr_el0
    mrs     x4, tpidrro_el0
    mrs     x5, daif
    stp     x2, x3, [sp, #128]
    stp     x4, x5, [sp, #144]

    // In the result direction x0 carries status rather than a handle.
    mov     x9, x0
    mov     x10, x1
    ldr     x8, [x9, #{number}]
    ldr     x0, [x9, #{handle}]
    ldr     x1, [x9, #{tag}]
    ldp     x2, x3, [x9, #{words}]
    ldp     x4, x5, [x9, #{words} + 16]
    ldr     x6, [x9, #{reply}]
    ldr     x7, [x9, #{detail}]

    // SVC records the next PC and UDF its own (Arm ARM DDI 0487B.a §D1.10).
    // At .Lenter x9 is the start, x11 the expected ELR, w12 the expected ESR.
    mov     w12, #0x56000000         // EC = 0x15, IL = 1, immediate = 0
    adr     x9, .Linvoke
    adr     x11, .Lresume
    cbz     x10, .Lenter
    adr     x11, .Lfault
    cmp     x10, #1
    b.ne    .Lenter_fault
    mov     x0, x8
    adr     x9, .Lresume
    b       .Lenter
.Lenter_fault:
    mov     x9, x11
    mov     w12, #0x02000000         // EC = 0, IL = 1, ISS = 0
.Lenter:
    stp     x11, x12, [sp, #112]
    msr     elr_el1, x9
    msr     spsr_el1, xzr            // AArch64 EL0t, clear DAIF and NZCV
    msr     sp_el0, xzr
    msr     tpidr_el0, xzr
    msr     tpidrro_el0, xzr
    .irp reg,x9,x10,x11,x12,x13,x14,x15,x16,x17,x18,x19,x20,x21,x22,x23,x24,x25,x26,x27,x28,x29,x30
    mov     \reg, xzr
    .endr
    eret

// EL0, RFC-0007 §3. Only x8 changes. Echo the reply to EL1 on thread_exit.
.Linvoke:
    svc     #0
.Lresume:
    mov     x8, #{thread_exit}
    svc     #0
.Lfault:
    udf     #0

// Vector 8 selects SP_EL1. Keep x0–x8 intact until written back. An
// unexpected origin, site or syndrome goes to the ordinary fatal reporter.
.Lprobe_sync:
    mrs     x9, spsr_el1
    tst     x9, #0x1f                // M[4:0] must be EL0t
    b.ne    .Lprobe_unexpected
    mrs     x10, elr_el1
    mrs     x11, esr_el1
    ldp     x12, x13, [sp, #112]
    cmp     x10, x12
    b.ne    .Lprobe_unexpected
    cmp     w11, w13
    b.ne    .Lprobe_unexpected

    ldp     x30, x9, [sp, #96]
    str     x8, [x9, #{number}]
    str     x0, [x9, #{handle}]
    str     x1, [x9, #{tag}]
    stp     x2, x3, [x9, #{words}]
    stp     x4, x5, [x9, #{words} + 16]
    str     x6, [x9, #{reply}]
    str     x7, [x9, #{detail}]
    tst     w11, #0xfc000000         // Only SVC has a non-zero EC here.
    cset    w0, ne

    // Return to the boot caller using its saved LR, never the EL0 link.
    ldp     x2, x3, [sp, #128]
    ldp     x4, x5, [sp, #144]
    msr     sp_el0, x2
    msr     tpidr_el0, x3
    msr     tpidrro_el0, x4
    ldp     x28, x29, [sp, #80]
    ldp     x26, x27, [sp, #64]
    ldp     x24, x25, [sp, #48]
    ldp     x22, x23, [sp, #32]
    ldp     x20, x21, [sp, #16]
    ldp     x18, x19, [sp], #160
    msr     daif, x5
    ret
.size aarch64_user_trap, . - aarch64_user_trap
