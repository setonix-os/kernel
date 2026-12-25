// SPDX-License-Identifier: GPL-3.0-or-later

//! The pinned QEMU q35 PVH handoff in conventional RAM.

use setonix_memory::{
    ReportedRam,
    pvh::{ENTRY_SIZE, HEADER_SIZE, MAX_ENTRIES, pvh_memory_map, ram_from_pvh},
};

use crate::console::kprintln;

const CONVENTIONAL_RAM_START: usize = 0x500;
const CONVENTIONAL_RAM_END: usize = 0xa0000;

/// Copies bytes only from the firmware window inside the initial identity map.
fn copy_bytes(address: u64, output: &mut [u8]) -> bool {
    let Ok(start) = usize::try_from(address) else {
        return false;
    };
    let Some(end) = start.checked_add(output.len()) else {
        return false;
    };
    if start < CONVENTIONAL_RAM_START || end > CONVENTIONAL_RAM_END {
        return false;
    }

    for (address, byte) in (start..end).zip(output) {
        // SAFETY: The entire source is checked to be conventional RAM on
        // q35, before the VGA window. The initial mapping is an identity map
        // of the first 2 MiB. The loader entered the masked BSP after writing
        // the handoff and this kernel does not write or allocate in the window.
        *byte = unsafe { core::ptr::without_provenance::<u8>(address).read_volatile() };
    }
    true
}

/// Reads the firmware's descriptive RAM ranges without handing out memory.
pub(super) fn read_boot_ram(boot_info: u32) -> Option<ReportedRam> {
    let mut header = [0; HEADER_SIZE];
    if !copy_bytes(u64::from(boot_info), &mut header) {
        kprintln!("mm: PVH header is outside conventional RAM");
        return None;
    }
    let map = match pvh_memory_map(&header) {
        Ok(map) => map,
        Err(error) => {
            kprintln!("mm: invalid PVH header ({error:?})");
            return None;
        }
    };
    let mut buffer = [0; ENTRY_SIZE * MAX_ENTRIES];
    let entries = buffer.get_mut(..map.entries.checked_mul(ENTRY_SIZE)?)?;
    if !copy_bytes(map.address, entries) {
        kprintln!("mm: PVH memory table is outside conventional RAM");
        return None;
    }
    match ram_from_pvh(entries, map.entries) {
        Ok(ram) => Some(ram),
        Err(error) => {
            kprintln!("mm: invalid PVH RAM report ({error:?})");
            None
        }
    }
}
