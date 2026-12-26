// SPDX-License-Identifier: GPL-3.0-or-later
//
// QEMU q35, one boot CPU, interrupts masked throughout. Included after
// boot.s only for the fixed, stackless RFC-0007 register diagnostic.

.equ USER_DATA, 0x1b
.equ USER_CODE, 0x23
.equ IA32_STAR, 0xc0000081
.equ IA32_LSTAR, 0xc0000082
.equ IA32_FMASK, 0xc0000084
.equ IA32_FS_BASE, 0xc0000100
.equ IA32_GS_BASE, 0xc0000101

.section .text.probe, "ax", @progbits
.code64

// Boot-only, before the IDT. Clobber RAX, RCX, RDX and flags, preserving
// the PVH pointer in EBX. All addresses fit in 21 bits (linker assertion).
.Lprepare_probe:
    lea     rax, [rip + .Ltss]
    mov     [rip + .Lprobe_descriptor + 2], ax
    shr     eax, 16
    mov     [rip + .Lprobe_descriptor + 4], al
    mov     ax, 0x28
    ltr     ax

    // No TLS, kernel pointers or lazy FP state in the user context.
    mov     rax, cr0
    or      rax, (1 << 16) | (1 << 3)      // WP and TS
    mov     cr0, rax
    xor     eax, eax
    xor     edx, edx
    mov     fs, ax
    mov     gs, ax
    mov     ecx, IA32_FS_BASE
    wrmsr
    mov     ecx, IA32_GS_BASE
    wrmsr

    // SYSCALL synthesises CS and SS from STAR. Always exit via IRETQ.
    mov     ecx, IA32_STAR
    mov     edx, BOOT_CODE
    wrmsr
    xor     edx, edx
    mov     ecx, IA32_LSTAR
    lea     rax, [rip + .Lsyscall]
    wrmsr
    mov     ecx, IA32_FMASK
    mov     eax, 0x40700                  // Clear AC, DF, IF and TF
    wrmsr
    mov     ecx, IA32_EFER
    rdmsr
    or      eax, 1                        // SCE, preserving long mode
    wrmsr
    ret

// SysV: RDI = input, RSI = user PC, RDX = expected trap PC, RCX = output.
// Keep all callee-saved registers and both kernel values on the boot
// stack. TSS.RSP0 is also the single CPU's trusted SYSCALL scratch.
.globl x86_enter
.type x86_enter, @function
x86_enter:
    push    rbx
    push    rbp
    push    r12
    push    r13
    push    r14
    push    r15
    push    rcx
    push    rdx
    mov     [rip + .Lrsp0], rsp

    // Fixed ring 3 frame. No user stack or external IRQs in this test.
    push    USER_DATA
    push    0
    push    2
    push    USER_CODE
    push    rsi

    // RFC-0007 §3. Only the nine supplied words cross into ring 3.
    mov     rcx, rdi
    mov     rax, [rcx + {number}]
    mov     rdi, [rcx + {handle}]
    mov     rsi, [rcx + {tag}]
    mov     rdx, [rcx + {words}]
    mov     r10, [rcx + {words} + 8]
    mov     r8, [rcx + {words} + 16]
    mov     r9, [rcx + {words} + 24]
    mov     r12, [rcx + {reply}]
    mov     r13, [rcx + {detail}]
    xor     ebx, ebx
    xor     ebp, ebp
    xor     ecx, ecx
    xor     r11d, r11d
    xor     r14d, r14d
    xor     r15d, r15d
    iretq

// Intel SDM Vol. 3A, Fig. 5-12. Match the full #PF error code, CR2
// and saved instruction as a tuple. RBX and RBP are saved by x86_enter.
.globl x86_probe_pf
x86_probe_pf:
    mov     rbx, cr2
    cmp     qword ptr [rsp + 16], USER_CODE
    jne     .Lunexpected
    mov     rcx, [rsp + 8]
    cmp     qword ptr [rsp], 5            // P | U/S (user read)
    je      .Lread_fault
    cmp     qword ptr [rsp], 7            // P | W/R | U/S (user write)
    jne     .Lunexpected
    lea     rbp, [rip + .Luser_padding]
    lea     r11, [rip + x86_write_guard]
    jmp     .Lcheck_address
.Lread_fault:
    lea     rbp, [rip + .Lprivileged_sentinel]
    lea     r11, [rip + x86_read_guard]
.Lcheck_address:
    cmp     rbx, rbp
    jne     .Lunexpected
    jmp     .Lcheck_site

// User #UD has no error code. Only the deliberate UD2 can return.
.globl x86_probe_ud
x86_probe_ud:
    cmp     qword ptr [rsp + 8], USER_CODE
    jne     .Lunexpected
    mov     rcx, [rsp]
    lea     r11, [rip + x86_fault]
.Lcheck_site:
    cmp     rcx, r11
    jne     .Lunexpected
    mov     rsp, [rip + .Lrsp0]
    mov     r11d, 1
    jmp     .Lreturn

// SYSCALL supplies the next PC in RCX but leaves the user RSP in place.
// Restore the trusted stack before any stack access. R11 is disposable.
.Lsyscall:
    mov     rsp, [rip + .Lrsp0]
    xor     r11d, r11d
.Lreturn:
    pop     rbx
    cmp     rcx, rbx
    jne     .Lunexpected
    pop     rcx
    mov     [rcx + {number}], rax
    mov     [rcx + {handle}], rdi
    mov     [rcx + {tag}], rsi
    mov     [rcx + {words}], rdx
    mov     [rcx + {words} + 8], r10
    mov     [rcx + {words} + 16], r8
    mov     [rcx + {words} + 24], r9
    mov     [rcx + {reply}], r12
    mov     [rcx + {detail}], r13

    // Restore the boot data selectors and SysV context. Return a bool
    // in EAX (true for the expected fault, false for a system call).
    mov     ax, BOOT_DATA
    mov     ds, ax
    mov     es, ax
    mov     ss, ax
    mov     eax, r11d
    pop     r15
    pop     r14
    pop     r13
    pop     r12
    pop     rbp
    pop     rbx
    ret
.Lunexpected:
    // Do not turn a rejected user trap into a kernel exception report.
    // Interrupts are already masked on both paths here.
    hlt
    jmp     .Lunexpected
.size x86_enter, . - x86_enter

// The entire user mapping. Before each SYSCALL, check all general
// registers outside the nine supplied words, including the zero stack
// pointer. A mismatch takes UD2 at a site the fault path will reject.
.section .text.probe_user, "ax", @progbits
.balign 4096
.macro check_user_state
    or      rbx, rbp
    or      rbx, rcx
    or      rbx, rsp
    or      rbx, r11
    or      rbx, r14
    or      rbx, r15
    jnz     x86_exited
    mov     cx, cs
    cmp     cx, USER_CODE
    jne     x86_exited
.endm
.globl x86_invoke, x86_resume, x86_exited, x86_fault
x86_invoke:
    check_user_state
    syscall
x86_resume:
    check_user_state
    test    rdi, rdi                    // No invoked handle on a reply.
    jnz     x86_exited
    mov     rdi, rax
    mov     eax, {thread_exit}
    syscall
x86_exited:
    ud2
x86_fault:
    ud2

// Check the RFC-0007 §3 register assignments in ring 3 so matching
// mistakes in the kernel's load and save offsets cannot cancel out.
.macro expect_word reg, value
    movabs  rcx, \value
    cmp     \reg, rcx
    jne     x86_exited
.endm
.globl x86_verify_words
x86_verify_words:
    check_user_state
    expect_word rdi, 0x1111111111111111
    expect_word rsi, 0x2222222222222222
    expect_word rdx, 0x3333333333333333
    expect_word r10, 0x4444444444444444
    expect_word r8,  0x5555555555555555
    expect_word r9,  0x6666666666666666
    expect_word r12, 0x7777777777777777
    expect_word r13, 0x8888888888888888
    expect_word rax, 0x9999999999999999
    jmp     x86_fault

// A successful access falls through to an unrecognised UD2. Neither
// instruction touches live data, even if the permission check fails.
.globl x86_read_guard, x86_write_guard
x86_read_guard:
    mov     cl, [rip + .Lprivileged_sentinel]
    ud2
x86_write_guard:
    mov     byte ptr [rip + .Luser_padding], 0
    ud2
.Luser_padding:
    .fill   4096 - (. - x86_invoke), 1, 0xcc

// Keep the read target alone on a supervisor-only identity-mapped page.
.section .rodata.probe, "a", @progbits
.balign 4096
.Lprivileged_sentinel:
    .fill   4096, 1, 0xa5

// Intel SDM Vol. 3A, 64-bit TSS. The I/O bitmap starts beyond the
// segment limit so the user code cannot use any port, including COM1.
.section .data.probe, "aw", @progbits
.balign 16
.Ltss:
    .zero   4
.Lrsp0:
    .quad   0
    .zero   24
    .quad   .List_debug, .List_nmi, .List_double, .List_machine
    .zero   34
    .word   104

.section .bss.probe, "aw", @nobits
.balign 4096
.Lprobe_pt:
    .skip 4096
    // Independent descending stacks for the four IST gates (RFC-0006 §9).
    .skip 16384
.List_debug:
    .skip 16384
.List_nmi:
    .skip 16384
.List_double:
    .skip 16384
.List_machine:
