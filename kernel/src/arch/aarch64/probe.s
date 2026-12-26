// SPDX-License-Identifier: GPL-3.0-or-later
//
// RFC-0007 §18, increment 3. QEMU virt, one boot CPU, fixed trusted fragment.
// Translation covers only this transition and the EL0 page. Retire this
// diagnostic with the physical boot path at RFC-0005 §18, increment 9.

.section .text.probe, "ax"
.balign 4

// AAPCS64: x0 points to the input, x1 selects the entry, x2 points to the
// separate output snapshot. Returns w0 = 1 for SVC, 0 for an expected
// fault. Clobbers x0–x17 and NZCV. The boot core runs on SP_EL1 with
// DAIF masked and FP/SIMD disabled throughout EL1.
.globl aarch64_user_trap
.type aarch64_user_trap, %function
aarch64_user_trap:
    // Keep the kernel continuation and its data pointer out of EL0.
    stp     x18, x19, [sp, #-208]!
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
    // At .Lenter x9 is the start, x11 the expected ELR, w12 the expected
    // ESR and x13 the expected FAR (zero when the exception has no FAR).
    mov     x13, xzr
    mov     w12, #0x56000000         // EC = 0x15, IL = 1, immediate = 0
    adr     x9, .Linvoke
    adr     x11, .Lresume
    cbz     x10, .Lenter
    adr     x11, .Lfault
    cmp     x10, #1
    b.ne    .Lenter_fault
    mov     x0, x8
    mov     x8, xzr                  // The syscall number is input only.
    adr     x9, .Lresume
    b       .Lenter
.Lenter_fault:
    adr     x9, .Lverify_words
    mov     w12, #0x02000000         // EC = 0, IL = 1, ISS = 0
    cmp     x10, #2
    b.eq    .Lenter

    // Arm DDI 0601 (2024-12), ESR_EL1. Lower-EL Data Abort, IL = 1,
    // level 3 permission fault. Only the store sets WnR. Require a valid
    // FAR and reject a fault on the table walk or any other syndrome.
    mov     w12, #0x92000000
    orr     w12, w12, #0xf
    adr     x9, .Lread_guard
    adr     x11, .Lload
    adr     x13, .Lsentinel
    cmp     x10, #3
    b.eq    .Lenter
    cmp     x10, #4
    b.ne    .Lprobe_unexpected
    orr     w12, w12, #(1 << 6)
    adr     x9, .Lwrite_guard
    adr     x11, .Lstore
    adr     x13, .Lpadding
.Lenter:
    stp     x11, x12, [sp, #112]
    msr     elr_el1, x9
    msr     spsr_el1, xzr            // AArch64 EL0t, clear DAIF and NZCV
    msr     sp_el0, xzr
    msr     tpidr_el0, xzr
    msr     tpidrro_el0, xzr

    // Neither boot path uses translation or caches. Preserve its controls
    // for the return to Rust. The current page stays at the same address.
    mrs     x14, sctlr_el1
    mrs     x15, mair_el1
    mrs     x16, tcr_el1
    mrs     x17, ttbr0_el1
    stp     x13, x14, [sp, #160]
    stp     x15, x16, [sp, #176]
    str     x17, [sp, #192]

    // Arm ARM DDI 0487B.a §D4. 47-bit VAs, 4 KiB granules, 32-bit PAs,
    // TTBR1 walks disabled. Normal non-cacheable pages and table walks.
    // No kernel data, stack or Rust access until the vectors turn the MMU off.
    .equ PROBE_TCR, 17 | (3 << 12) | (17 << 16) | (1 << 23) | (2 << 30)
    mov     x9, #0x44
    msr     mair_el1, x9
    movz    x9, #(PROBE_TCR & 0xffff)
    movk    x9, #(PROBE_TCR >> 16), lsl #16
    msr     tcr_el1, x9
    isb
    adrp    x9, .Llevel0
    msr     ttbr0_el1, x9
    isb
    dsb     sy
    tlbi    vmalle1
    dsb     sy
    isb
    // Cortex-A72 TRM table 4-44. RES1 as in boot.s, plus WXN and M.
    .equ PROBE_SCTLR, (3 << 28) | (3 << 22) | (1 << 20) | (1 << 19) | (1 << 11) | 1
    movz    x9, #(PROBE_SCTLR & 0xffff)
    movk    x9, #(PROBE_SCTLR >> 16), lsl #16
    msr     sctlr_el1, x9
    isb
    .irp reg,x9,x10,x11,x12,x13,x14,x15,x16,x17,x18,x19,x20,x21,x22,x23,x24,x25,x26,x27,x28,x29,x30
    mov     \reg, xzr
    .endr
    eret

// Called before the first stack access on every vector, including fatal
// exceptions outside the probe. Return the interrupted SCTLR in x9.
.Lprobe_mmu_off:
    mrs     x9, sctlr_el1
    tbz     x9, #0, .Loff
    dsb     sy
    bic     x10, x9, #1
    msr     sctlr_el1, x10
    isb
    tlbi    vmalle1
    dsb     sy
    isb
.Loff:
    ret

// Vector 8 selects SP_EL1. Keep x0–x8 intact until written back. An
// unexpected origin, site or syndrome goes to the ordinary fatal reporter.
.Lprobe_sync:
    bl      .Lprobe_mmu_off
    tbz     x9, #0, .Lprobe_unexpected
    ldp     x13, x14, [sp, #160]
    ldp     x15, x16, [sp, #176]
    ldr     x17, [sp, #192]
    msr     sctlr_el1, x14
    msr     mair_el1, x15
    msr     tcr_el1, x16
    isb
    msr     ttbr0_el1, x17
    isb
    mrs     x9, spsr_el1
    tst     x9, #0x1f                // M[4:0] must be EL0t
    b.ne    .Lprobe_unexpected
    cbz     x13, .Lcheck_site
    mrs     x10, far_el1
    cmp     x10, x13
    b.ne    .Lprobe_unexpected
.Lcheck_site:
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
    lsr     w11, w11, #26
    cmp     w11, #0x15               // SVC only
    cset    w0, eq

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
    ldp     x18, x19, [sp], #208
    msr     daif, x5
    ret
.size aarch64_user_trap, . - aarch64_user_trap

.Lsentinel:
    .byte   0xa5                     // Only the read test targets this byte.

// The entire EL0 page. No kernel text or data may share it. This fixed
// fragment has no stack or TLS. Check the actual state after ERET, before
// clobbering any scratch register. A mismatch takes UDF at the wrong PC.
.balign 4096
.macro check_user_state
    .irp reg,x9,x10,x11,x12,x13,x14,x15,x16,x17,x18,x19,x20,x21,x22,x23,x24,x25,x26,x27,x28,x29,x30
    cbnz    \reg, .Ldirty
    .endr
    mov     x9, sp
    cbnz    x9, .Ldirty
    mrs     x9, tpidr_el0
    cbnz    x9, .Ldirty
    mrs     x9, tpidrro_el0
    cbnz    x9, .Ldirty
.endm
.globl __probe_user
__probe_user:
.Linvoke:
    check_user_state
    svc     #0
.Lresume:
    check_user_state
    cbnz    x8, .Ldirty
    mov     x8, #{thread_exit}       // Echo the reply to EL1 on thread_exit.
    svc     #0
.Lfault:
    udf     #0
.Ldirty:
    udf     #0

// Inspect the RFC-0007 §3 register assignments independently of the
// kernel's load and save offsets. A matching swap must still fail.
.macro expect_word reg, value
    mov     x9, #\value
    cmp     \reg, x9
    b.ne    .Ldirty
.endm
.Lverify_words:
    check_user_state
    expect_word x0, 0x1111111111111111
    expect_word x1, 0x2222222222222222
    expect_word x2, 0x3333333333333333
    expect_word x3, 0x4444444444444444
    expect_word x4, 0x5555555555555555
    expect_word x5, 0x6666666666666666
    expect_word x6, 0x7777777777777777
    expect_word x7, 0x8888888888888888
    expect_word x8, 0x9999999999999999
    b       .Lfault
.Lread_guard:
    adr     x9, .Lsentinel
.Lload:
    ldrb    w10, [x9]
    udf     #0
.Lwrite_guard:
    adr     x9, .Lpadding
.Lstore:
    strb    wzr, [x9]
    udf     #0
.Lpadding:
    .byte   0x5a
    .fill   4096 - (. - __probe_user), 1, 0

// AArch64 stage 1 descriptors, Arm ARM DDI 0487B.a §D4. The linker
// checks the two VAs. Follow L0[0], L1[1], L2[1] to L3[1] and L3[2].
// The remaining descriptors, including every alias, are invalid.
.section .rodata.probe, "a"
.balign 4096
.Llevel0:
    .quad   .Llevel1 + 3
.balign 4096, 0
.Llevel1:
    .zero   8
    .quad   .Llevel2 + 3
.balign 4096, 0
.Llevel2:
    .zero   8
    .quad   .Llevel3 + 3
.balign 4096, 0
.Llevel3:
    .equ PAGE_RO, 3 | (2 << 6) | (3 << 8) | (1 << 10) // AP=10, inner shareable, AF
    .equ USER, (1 << 6) | (1 << 11)                    // AP=11, not global
    .zero   8
    .quad   __vectors + PAGE_RO + (1 << 54)           // EL1 RX, UXN
    .quad   __probe_user + PAGE_RO + USER + (1 << 53) // EL0 RX, PXN
.balign 4096, 0
