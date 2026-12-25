// SPDX-License-Identifier: GPL-3.0-or-later

//! The boot IDT and terminal CPU exception reporter for QEMU `q35`.

use core::{arch::asm, cell::UnsafeCell, mem::size_of};

use crate::console::kprintln;

const EXCEPTION_COUNT: usize = 32;
const NO_ERROR_CODE: i64 = -1;
const PAGE_FAULT: u64 = 14;
const PRESENT_INTERRUPT_GATE: u8 = 0x8e;

core::arch::global_asm!(
    include_str!("vectors.s"),
    no_error_code = const NO_ERROR_CODE,
    probe = const if cfg!(feature = "syscall-selftest") { 1 } else { 0 },
);

// SAFETY: vectors.s defines 32 aligned, read-only 64-bit entry addresses.
unsafe extern "C" {
    static x86_exception_entries: [u64; EXCEPTION_COUNT];
}

/// A long-mode interrupt gate as read by the CPU.
#[derive(Clone, Copy)]
#[repr(C, align(16))]
struct Gate {
    offset_low: u16,
    selector: u16,
    ist: u8,
    attributes: u8,
    offset_middle: u16,
    offset_high: u32,
    reserved: u32,
}

impl Gate {
    const MISSING: Self = Self {
        offset_low: 0,
        selector: 0,
        ist: 0,
        attributes: 0,
        offset_middle: 0,
        offset_high: 0,
        reserved: 0,
    };

    const fn interrupt(address: u64, selector: u16) -> Self {
        let [byte0, byte1, byte2, byte3, byte4, byte5, byte6, byte7] = address.to_le_bytes();
        Self {
            offset_low: u16::from_le_bytes([byte0, byte1]),
            selector,
            ist: 0,
            attributes: PRESENT_INTERRUPT_GATE,
            offset_middle: u16::from_le_bytes([byte2, byte3]),
            offset_high: u32::from_le_bytes([byte4, byte5, byte6, byte7]),
            reserved: 0,
        }
    }
}

type Table = [Gate; EXCEPTION_COUNT];

#[repr(C, packed)]
struct Idtr {
    limit: u16,
    base: *const Table,
}

const _: () = {
    assert!(size_of::<Gate>() == 16);
    assert!(size_of::<Idtr>() == 10);
    assert!(size_of::<Table>() <= 0x10000);
};

struct BootIdt(UnsafeCell<Table>);

// SAFETY: The boot CPU writes the table once before loading IDTR. Once
// published, the table is shared read-only with the CPU for the rest of boot.
unsafe impl Sync for BootIdt {}

static IDT: BootIdt = BootIdt(UnsafeCell::new([Gate::MISSING; EXCEPTION_COUNT]));

/// Installs the processor exception gates on the boot CPU.
///
/// # Safety
///
/// Call exactly once on the boot CPU in long mode at ring 0 with external
/// interrupts masked. The current code segment and boot stack must remain
/// valid for the lifetime of the IDT.
pub(super) unsafe fn initialise() {
    let selector: u16;
    // SAFETY: Reading CS is valid in long mode and gives the active code selector.
    unsafe {
        asm!("mov {selector:x}, cs", selector = out(reg) selector,
            options(nomem, nostack, preserves_flags));
    }

    // SAFETY: Each element is a linker-resolved address emitted by vectors.s.
    let gates = unsafe { x86_exception_entries }.map(|address| Gate::interrupt(address, selector));
    // These can arrive after SYSCALL but before its first instruction
    // restores RSP. The probe boot stub has already loaded the TSS.
    #[cfg(feature = "syscall-selftest")]
    let gates = {
        let mut gates = gates;
        gates[1].ist = 1; // #DB
        gates[2].ist = 2; // NMI
        gates[8].ist = 3; // #DF
        gates[18].ist = 4; // #MC
        gates
    };
    let table = IDT.0.get();

    // SAFETY: The caller guarantees exclusive access before loading IDTR.
    unsafe { table.write(gates) };

    // IDTR takes the offset of the last byte in the table.
    let [low, high, ..] = (size_of::<Table>() - 1).to_le_bytes();
    let descriptor = Idtr {
        limit: u16::from_le_bytes([low, high]),
        base: table,
    };
    // SAFETY: The boot CPU is at ring 0. The instruction reads the packed
    // descriptor, and the table it names is initialised in permanent storage.
    unsafe {
        asm!("lidt [{}]", in(reg) &raw const descriptor, options(nostack, preserves_flags));
    }
}

const fn exception_name(vector: u64) -> &'static str {
    match vector {
        0 => "Divide error (#DE)",
        1 => "Debug exception (#DB)",
        2 => "Non-maskable interrupt (NMI)",
        3 => "Breakpoint (#BP)",
        4 => "Overflow (#OF)",
        5 => "Bound range exceeded (#BR)",
        6 => "Invalid opcode (#UD)",
        7 => "Device not available (#NM)",
        8 => "Double fault (#DF)",
        10 => "Invalid TSS (#TS)",
        11 => "Segment not present (#NP)",
        12 => "Stack segment fault (#SS)",
        13 => "General protection fault (#GP)",
        PAGE_FAULT => "Page fault (#PF)",
        16 => "x87 floating-point exception (#MF)",
        17 => "Alignment check (#AC)",
        18 => "Machine check (#MC)",
        19 => "SIMD floating-point exception (#XM)",
        20 => "Virtualisation exception (#VE)",
        21 => "Control protection exception (#CP)",
        29 => "VMM communication exception (#VC)",
        30 => "Security exception (#SX)",
        _ => "Unrecognised processor exception",
    }
}

fn fault_address() -> u64 {
    let address: u64;
    // SAFETY: The exception entry runs at ring 0 and reads CR2 for page faults.
    unsafe {
        asm!("mov {}, cr2", out(reg) address, options(nomem, nostack, preserves_flags));
    }
    address
}

/// Prints kernel frames only and halts with interrupts masked.
#[unsafe(no_mangle)]
extern "C" fn x86_exception(vector: u64, error: i64, rip: u64, cs: u64, rflags: u64) -> ! {
    report(vector, error, rip, cs, rflags);
    super::halt()
}

fn report(vector: u64, error: i64, rip: u64, cs: u64, rflags: u64) {
    // A user exception must not grant an alternate path to the UART.
    if cs & 3 != 0 {
        return;
    }
    let page_address = (vector == PAGE_FAULT).then(fault_address);

    kprintln!();
    kprintln!("[EXCEPTION] {} (vector {vector})", exception_name(vector));
    kprintln!("  RIP    = {rip:#018x}");
    kprintln!("  CS     = {cs:#06x}");
    kprintln!("  RFLAGS = {rflags:#018x}");
    if error != NO_ERROR_CODE {
        kprintln!("  ERROR  = {error:#018x}");
    }
    if let Some(address) = page_address {
        kprintln!("  CR2    = {address:#018x}");
    }
    kprintln!();
    kprintln!("Core halted.");
}

/// Exercise every unprivileged selector level, including the path that
/// would otherwise read CR2. No bytes may appear in the boot transcript.
#[cfg(feature = "syscall-selftest")]
pub(super) fn check_user_reports() {
    for level in 1..=3 {
        report(PAGE_FAULT, 5, 0x1000, 0x20 | level, 2);
        report(6, NO_ERROR_CODE, 0x2000, 0x20 | level, 2);
    }
    // The test itself emits one fixed line so skipping the fixture fails CI.
    kprintln!("user fault reporter checked");
}
