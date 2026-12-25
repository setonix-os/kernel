// SPDX-License-Identifier: GPL-3.0-or-later
//
// The QEMU q35 direct ELF entry follows the Xen x86/HVM boot ABI (RFC-0008).
// The loader enters at ring 0 in 32-bit protected mode with paging disabled
// and flat segments. EBX holds the physical address of its boot information.

.equ XEN_ELFNOTE_PHYS32_ENTRY, 18
.equ BOOT_CODE, 0x08
.equ BOOT_DATA, 0x10
.equ PAGE_PRESENT, 1 << 0
.equ PAGE_WRITABLE, 1 << 1
.equ PAGE_LARGE, 1 << 7
.equ CR4_PAE, 1 << 5
.equ CR0_PG, 1 << 31
.equ IA32_EFER, 0xc0000080
.equ EFER_LME, 1 << 8

.section .note.Xen, "a", @note
.balign 4
    .long 4                          // Owner size, including its terminator
    .long 4                          // Physical entry address is 32 bits
    .long XEN_ELFNOTE_PHYS32_ENTRY
    .asciz "Xen"
    .long _start

.section .text.boot, "ax", @progbits
.code32
.globl _start
.type _start, @function
_start:
    cli
    cld

    // Clear Rust's BSS and all three paging structures before any reads.
    xor     eax, eax
    mov     edi, offset __bss_start
    mov     ecx, offset __bss_end
    sub     ecx, edi
    rep stosb

    // Use one 2 MiB leaf. The entries' upper halves were cleared with BSS.
    // The linker bounds the image and stack below the leaf's end.
    mov     eax, offset .Lboot_pdpt
    or      eax, PAGE_PRESENT | PAGE_WRITABLE
    mov     dword ptr [.Lboot_pml4], eax
    mov     eax, offset .Lboot_pd
    or      eax, PAGE_PRESENT | PAGE_WRITABLE
    mov     dword ptr [.Lboot_pdpt], eax
    mov     dword ptr [.Lboot_pd], PAGE_PRESENT | PAGE_WRITABLE | PAGE_LARGE

    lgdt    [.Lboot_gdtr]
    // A CR4 value with PAE alone selects four-level paging.
    mov     eax, CR4_PAE
    mov     cr4, eax
    mov     eax, offset .Lboot_pml4
    mov     cr3, eax

    mov     ecx, IA32_EFER
    rdmsr
    or      eax, EFER_LME
    wrmsr
    mov     eax, cr0
    or      eax, CR0_PG
    mov     cr0, eax

    // Far jump with a 32-bit offset and 16-bit selector (JMP ptr16:32).
    // Loading the long-mode code selector completes the transition.
    .byte   0xea
    .long   .Lboot64
    .word   BOOT_CODE

.code64
.Lboot64:
    mov     ax, BOOT_DATA
    mov     ds, ax
    mov     es, ax
    mov     ss, ax
    lea     rsp, [rip + __stack_top]

    // The pre-call stack is 16-byte aligned, as required by the SysV ABI.
    // EBX has survived the bootstrap and supplies Rust's first argument.
    mov     edi, ebx
    call    rust_entry
.Lpark:
    hlt
    jmp     .Lpark
.size _start, . - _start

.section .rodata.boot_gdt, "a", @progbits
.balign 8
.Lboot_gdt:
    .quad   0
    .quad   0x00af9b000000ffff       // Ring 0 execute/read, L=1 and D=0
    .quad   0x00cf93000000ffff       // Ring 0 read/write, flat data
.Lboot_gdtr:
    .word   .Lboot_gdtr - .Lboot_gdt - 1
    .long   .Lboot_gdt

.section .bss.boot_tables, "aw", @nobits
.balign 4096
.Lboot_pml4:
    .skip 4096
.Lboot_pdpt:
    .skip 4096
.Lboot_pd:
    .skip 4096
