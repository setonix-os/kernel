// SPDX-License-Identifier: GPL-3.0-or-later

//! The 16550-compatible COM1 UART on QEMU's `q35` machine.
//!
//! The boot console uses the transmitter in polled mode on the boot CPU.
//! Register definitions follow the PC16550D data sheet.

use core::arch::asm;

const COM1_BASE: u16 = 0x03f8;
const TRANSMIT_HOLDING: u16 = 0;
const INTERRUPT_ENABLE: u16 = 1;
const DIVISOR_LOW: u16 = 0;
const DIVISOR_HIGH: u16 = 1;
const FIFO_CONTROL: u16 = 2;
const LINE_CONTROL: u16 = 3;
const MODEM_CONTROL: u16 = 4;
const LINE_STATUS: u16 = 5;

const EIGHT_DATA_BITS: u8 = 0b11;
const DIVISOR_LATCH_ACCESS: u8 = 1 << 7;
const TRANSMIT_HOLDING_EMPTY: u8 = 1 << 5;

/// Configures COM1 for 115,200 baud, eight data bits, no parity and one stop bit.
pub(super) fn initialise() {
    // DLAB selects the two divisor registers in place of the data and
    // interrupt registers. Clear it before disabling interrupts.
    write_register(LINE_CONTROL, EIGHT_DATA_BITS);
    write_register(INTERRUPT_ENABLE, 0);
    write_register(FIFO_CONTROL, 0);
    write_register(MODEM_CONTROL, 0);

    // The q35 UART's base baud rate is 115,200, so use a divisor of one.
    write_register(LINE_CONTROL, EIGHT_DATA_BITS | DIVISOR_LATCH_ACCESS);
    write_register(DIVISOR_LOW, 1);
    write_register(DIVISOR_HIGH, 0);
    write_register(LINE_CONTROL, EIGHT_DATA_BITS);
}

/// Transmits a string, translating `\n` into `\r\n`.
pub(super) fn write_str(s: &str) {
    for byte in s.bytes() {
        if byte == b'\n' {
            write_byte(b'\r');
        }
        write_byte(byte);
    }
}

fn write_byte(byte: u8) {
    while !try_write_byte(byte) {
        core::hint::spin_loop();
    }
}

/// Check the holding register once. The boot core is the only writer.
pub(super) fn try_write_byte(byte: u8) -> bool {
    if line_status() & TRANSMIT_HOLDING_EMPTY == 0 {
        return false;
    }
    write_register(TRANSMIT_HOLDING, byte);
    true
}

fn write_register(offset: u16, value: u8) {
    // SAFETY: All callers use named offsets within q35's COM1 I/O range.
    // The boot stub enters Rust in ring 0 and COM1 is owned by this module.
    unsafe {
        asm!("out dx, al", in("dx") COM1_BASE + offset, in("al") value,
            options(nomem, nostack, preserves_flags));
    }
}

fn line_status() -> u8 {
    let status: u8;
    // SAFETY: The line status port is in q35's COM1 I/O range. The boot stub
    // enters Rust in ring 0 and COM1 is owned by this module.
    unsafe {
        asm!("in al, dx", in("dx") COM1_BASE + LINE_STATUS, out("al") status,
            options(nomem, nostack, preserves_flags));
    }
    status
}
