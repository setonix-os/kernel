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
.equ PAGE_USER, 1 << 2
.equ PAGE_LARGE, 1 << 7
.equ TABLE_FLAGS, PAGE_PRESENT | PAGE_WRITABLE | ({probe} * PAGE_USER)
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

    // Clear Rust's BSS and all paging structures before any reads.
    xor     eax, eax
    mov     edi, offset __bss_start
    mov     ecx, offset __bss_end
    sub     ecx, edi
    rep stosb

    // The linker bounds the image and stack below 2 MiB. The entries'
    // upper halves were cleared with BSS.
    mov     eax, offset .Lboot_pdpt
    or      eax, TABLE_FLAGS
    mov     dword ptr [.Lboot_pml4], eax
    mov     eax, offset .Lboot_pd
    or      eax, TABLE_FLAGS
    mov     dword ptr [.Lboot_pdpt], eax
.if {probe}
    // Split the identity mapping before enabling paging. All parents
    // permit user access, but exactly one 4 KiB leaf grants it, read-only.
    mov     eax, offset .Lprobe_pt
    or      eax, TABLE_FLAGS
    mov     dword ptr [.Lboot_pd], eax
    xor     ecx, ecx
    mov     eax, PAGE_PRESENT | PAGE_WRITABLE
.Lmap_page:
    mov     dword ptr [.Lprobe_pt + ecx * 8], eax
    add     eax, 4096
    inc     ecx
    cmp     ecx, 512
    jne     .Lmap_page
    mov     eax, offset x86_invoke
    mov     ecx, eax
    shr     ecx, 12
    or      eax, PAGE_PRESENT | PAGE_USER
    mov     dword ptr [.Lprobe_pt + ecx * 8], eax
.else
    mov     dword ptr [.Lboot_pd], PAGE_PRESENT | PAGE_WRITABLE | PAGE_LARGE
.endif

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
.if {probe}
    call    .Lprepare_probe
.endif

    // The pre-call stack is 16-byte aligned, as required by the SysV ABI.
    // EBX has survived the bootstrap and supplies Rust's first argument.
    mov     edi, ebx
    call    rust_entry
.Lpark:
    hlt
    jmp     .Lpark
.size _start, . - _start

.if {probe}
.section .data.boot_gdt, "aw", @progbits   // LTR writes the busy bit.
.else
.section .rodata.boot_gdt, "a", @progbits
.endif
.balign 8
.Lboot_gdt:
    .quad   0
    .quad   0x00af9b000000ffff       // Ring 0 execute/read, L=1 and D=0
    .quad   0x00cf93000000ffff       // Ring 0 read/write, flat data
.if {probe}
    .quad   0x00cff3000000ffff       // Ring 3 data, selector 0x1b
    .quad   0x00affb000000ffff       // Ring 3 long code, selector 0x23
.Lprobe_descriptor:
    .quad   0x0000890000000067, 0    // Available TSS, limit 103, base set below
.endif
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
