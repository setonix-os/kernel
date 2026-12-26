/* SPDX-License-Identifier: GPL-3.0-or-later */

/*
 * Memory layout for AArch64, QEMU 'virt'.
 *
 * The machine places RAM at 0x4000_0000 and QEMU's `-kernel` loads an ELF at the
 * physical addresses its segments declare. Reserve the first 2 MiB of RAM
 * for QEMU's device tree by starting the image at 0x4020_0000. With the MMU
 * off, the load address is also the address the image runs at.
 */

ENTRY(_start)

SECTIONS
{
    . = 0x40200000;
    __kernel_start = .;

    /*
     * .text.boot must come first and must not be discarded: it holds the ELF
     * entry point, and nothing in Rust references it, so KEEP is what stops the
     * linker from garbage-collecting the whole kernel's front door.
     */
    .text : ALIGN(4)
    {
        KEEP(*(.text.boot))
        /* Only syscall-selftest supplies this pair of isolated pages. */
        *(.text.probe)
        *(.text .text.*)
    }

    /* The probe's static translation tables encode these page indices. */
    ASSERT(!DEFINED(__probe_user) || (__vectors == 0x40201000 && __probe_user == 0x40202000),
           "AArch64 probe pages moved outside their static mappings")

    .rodata : ALIGN(8)
    {
        *(.rodata .rodata.*)
    }

    .data : ALIGN(8)
    {
        *(.data .data.*)
    }

    /*
     * The boot stub zeroes this range eight bytes at a time, so both bounds must
     * be 8-byte aligned. Getting that wrong would silently walk past __bss_end.
     */
    .bss : ALIGN(8)
    {
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(8);
        __bss_end = .;
    }

    /* Reserve the boot stack in a loadable segment without storing its bytes
     * in the ELF. The loader can then account for the full memory footprint. */
    .boot_stack (NOLOAD) : ALIGN(16)
    {
        __stack_bottom = .;
        . += 0x10000;
        __stack_top = .;
    }

    __kernel_end = .;

    /* panic = abort comes from the target spec, so unwind tables are dead
     * weight; the notes and comments are of no use to a bare-metal image. */
    /DISCARD/ :
    {
        *(.comment)
        *(.note .note.*)
        *(.eh_frame .eh_frame_hdr)
    }
}
