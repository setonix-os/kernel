// SPDX-License-Identifier: GPL-3.0-or-later

//! PL011 UART — the console on QEMU's AArch64 `virt` machine.
//!
//! Deliberately the smallest thing that can carry a character: no initialisation,
//! no interrupt path, no receive path. QEMU's PL011 model transmits without being
//! configured — nothing runs before a `-kernel` image — and a console that only
//! has to survive long enough to report a fault is worth more early on than a
//! complete driver. It will move to userspace once there is a userspace to move
//! it to — the Borrow Ledger puts drivers there.
//!
//! Designated `unsafe` module: all hardware access is memory-mapped I/O.
#![allow(unsafe_code, reason = "volatile access to the PL011 registers")]

use core::ptr;

/// Base of UART0 on the `virt` machine. Fixed by the machine model, not
/// discovered — device-tree parsing arrives with the driver framework.
const UART0_BASE: usize = 0x0900_0000;

/// Data register: a write transmits one byte.
const UART_DR: usize = 0x00;

/// Flag register.
const UART_FR: usize = 0x18;

/// `UART_FR` bit 5: transmit FIFO full.
const FR_TXFF: u32 = 1 << 5;

/// Transmits one byte, blocking until the FIFO has room for it.
fn write_byte(byte: u8) {
    while !try_write_byte(byte) {
        core::hint::spin_loop();
    }
}

/// Check the FIFO once. The boot core is the only writer.
pub(super) fn try_write_byte(byte: u8) -> bool {
    // `with_exposed_provenance` rather than an `as` cast: casting an integer to
    // a pointer is exactly the operation the strict-provenance API exists to
    // make explicit, and it keeps the intent legible to anyone auditing MMIO.
    let flags: *const u32 = ptr::with_exposed_provenance(UART0_BASE + UART_FR);
    let data: *mut u32 = ptr::with_exposed_provenance_mut(UART0_BASE + UART_DR);

    // SAFETY: On QEMU virt this is the aligned 32-bit PL011 flag register.
    // Only the boot CPU accesses this device, with translation off.
    if unsafe { ptr::read_volatile(flags) } & FR_TXFF != 0 {
        return false;
    }
    // SAFETY: The aligned 32-bit PL011 data register has the same lifetime
    // as the flag register. The sole writer has just checked the FIFO.
    unsafe { ptr::write_volatile(data, u32::from(byte)) };
    true
}

/// Transmits a string, translating `\n` into `\r\n`.
///
/// A serial terminal does not move the carriage on a bare line feed, so without
/// this every line after the first would start where the previous one ended.
pub(super) fn write_str(s: &str) {
    for byte in s.bytes() {
        if byte == b'\n' {
            write_byte(b'\r');
        }
        write_byte(byte);
    }
}
