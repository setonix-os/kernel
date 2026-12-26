/* SPDX-License-Identifier: GPL-3.0-or-later */

/*
 * Memory layout for the QEMU q35 PVH ELF (RFC-0008).
 *
 * The loader enters the 32-bit bootstrap named in the Xen note. All loadable
 * memory must fit in the stub's initial 2 MiB identity mapping.
 */

ENTRY(_start)

PHDRS
{
    code PT_LOAD FLAGS(5);
    constants PT_LOAD FLAGS(4);
    pvh PT_NOTE FLAGS(4);
    writable PT_LOAD FLAGS(6);
}

SECTIONS
{
    . = 0x100000;
    __kernel_start = .;

    .text :
    {
        KEEP(*(.text.boot))
        *(.text .text.*)
    } :code

    .rodata : ALIGN(0x1000)
    {
        *(.rodata .rodata.*)
    } :constants

    .note.Xen : ALIGN(4)
    {
        KEEP(*(.note.Xen))
    } :constants :pvh

    .data : ALIGN(0x1000)
    {
        *(.data .data.*)
        *(.got .got.*)
    } :writable

    .bss (NOLOAD) : ALIGN(0x1000)
    {
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        __bss_end = .;
    } :writable

    /* Include the stack in the writable segment's memory size only. */
    .boot_stack (NOLOAD) : ALIGN(16)
    {
        __stack_bottom = .;
        . += 0x10000;
        __stack_top = .;
    } :writable

    __kernel_end = .;
    ASSERT(__kernel_end <= 0x200000, "x86_64 kernel exceeds the bootstrap identity mapping")

    /DISCARD/ :
    {
        *(.comment)
        *(.note .note.*)
        *(.eh_frame .eh_frame_hdr)
    }
}
