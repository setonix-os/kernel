// SPDX-License-Identifier: GPL-3.0-or-later
//
// The 64-bit processor exception entries for the terminal boot IDT.
// The CPU pushes RIP, CS, RFLAGS, RSP and SS in order of increasing address.
// Exceptions with an error code put it below RIP. No software INT or
// external IRQ may use these entries while the kernel assumes that layout.

.section .rodata.exception_entries, "a", @progbits
.balign 8
.globl x86_exception_entries
.type x86_exception_entries, @object
x86_exception_entries:

.section .text.exception_entries, "ax", @progbits
.code64

.macro EXCEPTION vector, pushes_error=0
.Lexception_\vector:
    .if {probe} && (\vector == 6)
        // Preserve the hardware frame for user faults only. Kernel
        // faults still reach the normal reporter with the original CS.
        test    byte ptr [rsp + 8], 3
        jnz     x86_probe_ud
    .elseif {probe} && (\vector == 14)
        // #PF pushes an error code below the saved RIP.
        test    byte ptr [rsp + 16], 3
        jnz     x86_probe_pf
    .endif
    .if \pushes_error == 0
        push    {no_error_code}
    .endif
    push    \vector
    jmp     .Lreport_exception

    .pushsection .rodata.exception_entries, "a", @progbits
    .quad .Lexception_\vector
    .popsection
.endm

// Error-code vectors follow the Intel and AMD exception tables (RFC-0008).
EXCEPTION 0
EXCEPTION 1
EXCEPTION 2
EXCEPTION 3
EXCEPTION 4
EXCEPTION 5
EXCEPTION 6
EXCEPTION 7
EXCEPTION 8, 1
EXCEPTION 9
EXCEPTION 10, 1
EXCEPTION 11, 1
EXCEPTION 12, 1
EXCEPTION 13, 1
EXCEPTION 14, 1
EXCEPTION 15
EXCEPTION 16
EXCEPTION 17, 1
EXCEPTION 18
EXCEPTION 19
EXCEPTION 20
EXCEPTION 21, 1
EXCEPTION 22
EXCEPTION 23
EXCEPTION 24
EXCEPTION 25
EXCEPTION 26
EXCEPTION 27
EXCEPTION 28
EXCEPTION 29, 1
EXCEPTION 30, 1
EXCEPTION 31

.pushsection .rodata.exception_entries, "a", @progbits
.if (. - x86_exception_entries) != 32 * 8
    .error "expected exactly 32 exception entry addresses"
.endif
.size x86_exception_entries, . - x86_exception_entries
.popsection

.Lreport_exception:
    // Keep the frame intact while loading the SysV argument registers.
    mov     rdi, [rsp]
    mov     rsi, [rsp + 8]
    mov     rdx, [rsp + 16]
    mov     rcx, [rsp + 24]
    mov     r8, [rsp + 32]
    cld
    and     rsp, -16
    call    x86_exception
.Lexception_park:
    hlt
    jmp     .Lexception_park
