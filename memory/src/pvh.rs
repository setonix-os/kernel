// SPDX-License-Identifier: GPL-3.0-or-later

//! Xen PVH v1 memory handoff as supplied by the QEMU q35 option ROM.

use crate::{DisjointRanges, FirmwareBytes, PhysRange, ReportedRam};

/// Size in bytes of the version 1 start-info header.
pub const HEADER_SIZE: usize = 56;
/// Size in bytes of one PVH memory-map entry.
pub const ENTRY_SIZE: usize = 24;
/// Number of entries the QEMU option ROM can supply.
pub const MAX_ENTRIES: usize = 128;

const MAGIC: u32 = 0x336e_c578;
const VERSION: u32 = 1;
const RAM_TYPE: u32 = 1;

/// Location and extent of the memory-map table advertised in the header.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PvhMap {
    /// Physical byte address of the table.
    pub address: u64,
    /// Number of fixed-size entries in the table.
    pub entries: usize,
}

/// An invalid or unsupported PVH memory handoff.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PvhError {
    /// The buffer is shorter than the required header or table.
    Truncated,
    /// The start-info magic differs from the Xen PVH magic.
    InvalidMagic,
    /// The header uses a version other than the supported version 1.
    UnsupportedVersion,
    /// The direct boot profile cannot account for this additional payload.
    UnsupportedBootData,
    /// A version 1 reserved field is nonzero.
    NonzeroReserved,
    /// The table has no physical address or its end overflows.
    InvalidTableAddress,
    /// The table count is zero or exceeds the option ROM's bound.
    InvalidEntryCount,
    /// A described range has zero size or an unrepresentable end.
    InvalidRange,
    /// A RAM range overlaps another entry of any type.
    OverlappingRam,
    /// The table supplied no RAM ranges.
    NoRam,
}

/// Decodes the PVH version 1 memory-map location from the start-info header.
///
/// The caller checks that the advertised physical extent lies in mapped
/// firmware RAM before reading the table.
///
/// # Errors
///
/// Returns an error for an incomplete header, unsupported magic or version,
/// nonzero reserved word, extra boot data, absent table, out-of-bounds count or
/// address overflow.
pub fn pvh_memory_map(header: &[u8]) -> Result<PvhMap, PvhError> {
    if header.len() < HEADER_SIZE {
        return Err(PvhError::Truncated);
    }
    if read_u32(header, 0)? != MAGIC {
        return Err(PvhError::InvalidMagic);
    }
    if read_u32(header, 4)? != VERSION {
        return Err(PvhError::UnsupportedVersion);
    }
    if read_u32(header, 52)? != 0 {
        return Err(PvhError::NonzeroReserved);
    }

    // Xen start_info.h v1. The q35 diagnostic has no modules and never
    // follows the command line or RSDP. Keep those addresses in the low
    // memory we withhold below the image (RFC-0008 §8).
    if read_u32(header, 12)? != 0
        || read_u64(header, 16)? != 0
        || read_u64(header, 24)? >= 0x10_0000
        || read_u64(header, 32)? >= 0x10_0000
    {
        return Err(PvhError::UnsupportedBootData);
    }

    let address = read_u64(header, 40)?;
    let entries =
        usize::try_from(read_u32(header, 48)?).map_err(|_| PvhError::InvalidEntryCount)?;
    let bytes = u64::try_from(table_size(entries)?).map_err(|_| PvhError::InvalidEntryCount)?;
    if address == 0 || address.checked_add(bytes).is_none() {
        return Err(PvhError::InvalidTableAddress);
    }
    Ok(PvhMap { address, entries })
}

/// Collects the disjoint RAM ranges described by the declared PVH entries.
///
/// This inventory records only type 1 entries. Allocation requires separately
/// accounting for reserved and kernel-owned regions.
///
/// # Errors
///
/// Returns an error for an invalid count, truncated table, nonzero reserved
/// word, invalid range, RAM overlapping any other entry or a table with no RAM.
pub fn ram_from_pvh(entries: &[u8], entry_count: usize) -> Result<ReportedRam, PvhError> {
    let entries = entries
        .get(..table_size(entry_count)?)
        .ok_or(PvhError::Truncated)?;
    let records = entries.chunks_exact(ENTRY_SIZE).map(decode_entry);
    let mut ram = DisjointRanges::new();
    for record in records.clone() {
        let (range, kind) = record?;
        if kind == RAM_TYPE && !ram.push(range) {
            return Err(PvhError::OverlappingRam);
        }
    }
    if ram.ranges().next().is_none() {
        return Err(PvhError::NoRam);
    }
    // The HAL already copied the bounded table. Revisit that snapshot so
    // entries before the first RAM bank count too, with no second array.
    for record in records {
        let (range, kind) = record?;
        if kind != RAM_TYPE && ram.overlaps(range) {
            return Err(PvhError::OverlappingRam);
        }
    }
    Ok(ReportedRam(ram))
}

fn decode_entry(entry: &[u8]) -> Result<(PhysRange, u32), PvhError> {
    let base = read_u64(entry, 0)?;
    let size = read_u64(entry, 8)?;
    let kind = read_u32(entry, 16)?;
    if read_u32(entry, 20)? != 0 {
        return Err(PvhError::NonzeroReserved);
    }
    let range = PhysRange::new(base, size).ok_or(PvhError::InvalidRange)?;
    Ok((range, kind))
}

fn table_size(count: usize) -> Result<usize, PvhError> {
    if !(1..=MAX_ENTRIES).contains(&count) {
        return Err(PvhError::InvalidEntryCount);
    }
    count
        .checked_mul(ENTRY_SIZE)
        .ok_or(PvhError::InvalidEntryCount)
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, PvhError> {
    bytes
        .array(offset)
        .map(u32::from_le_bytes)
        .ok_or(PvhError::Truncated)
}

fn read_u64(bytes: &[u8], offset: usize) -> Result<u64, PvhError> {
    bytes
        .array(offset)
        .map(u64::from_le_bytes)
        .ok_or(PvhError::Truncated)
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "invalid fixtures must fail the test")]
mod tests {
    use super::*;
    use std::vec::Vec;

    fn write(bytes: &mut [u8], offset: usize, field: &[u8]) {
        bytes
            .get_mut(offset..offset + field.len())
            .expect("fixture field fits")
            .copy_from_slice(field);
    }

    fn header(address: u64, count: u32) -> [u8; HEADER_SIZE] {
        let mut bytes = [0; HEADER_SIZE];
        write(&mut bytes, 0, &MAGIC.to_le_bytes());
        write(&mut bytes, 4, &VERSION.to_le_bytes());
        write(&mut bytes, 40, &address.to_le_bytes());
        write(&mut bytes, 48, &count.to_le_bytes());
        bytes
    }

    fn entry(base: u64, size: u64, kind: u32) -> [u8; ENTRY_SIZE] {
        let mut bytes = [0; ENTRY_SIZE];
        write(&mut bytes, 0, &base.to_le_bytes());
        write(&mut bytes, 8, &size.to_le_bytes());
        write(&mut bytes, 16, &kind.to_le_bytes());
        bytes
    }

    #[test]
    fn reports_ram_from_the_q35_512_mib_handoff() {
        let bytes = [
            entry(0, 0x9fc00, 1),
            entry(0x9fc00, 0x400, 2),
            entry(0xf0000, 0x10000, 2),
            entry(0x0010_0000, 0x1fed_f000, 1),
            entry(0x1ffd_f000, 0x0002_1000, 2),
            entry(0xb000_0000, 0x1000_0000, 2),
            entry(0xfed1_c000, 0x4000, 2),
            entry(0xfffc_0000, 0x0004_0000, 2),
            entry(0x00fd_0000_0000, 0x0003_0000_0000, 2),
        ]
        .concat();
        let map = pvh_memory_map(&header(0x15c8, 9)).expect("Q35 PVH header");
        assert_eq!(map.address, 0x15c8);
        let ram = ram_from_pvh(&bytes, map.entries).expect("Q35 memory map");
        let ranges = ram
            .ranges()
            .map(|range| (range.base(), range.size()))
            .collect::<Vec<_>>();
        assert_eq!(ranges, [(0, 0x9fc00), (0x0010_0000, 0x1fed_f000)]);
    }

    #[test]
    fn refuses_modules_and_high_metadata_without_following_pointers() {
        let mut bytes = header(0x15c8, 9);
        write(&mut bytes, 24, &0x560_u64.to_le_bytes());
        assert!(pvh_memory_map(&bytes).is_ok());
        for offset in [12, 16] {
            let mut invalid = bytes;
            write(&mut invalid, offset, &1_u32.to_le_bytes());
            assert_eq!(pvh_memory_map(&invalid), Err(PvhError::UnsupportedBootData));
        }
        for offset in [24, 32] {
            write(&mut bytes, offset, &0xf_ffff_u64.to_le_bytes());
            assert!(pvh_memory_map(&bytes).is_ok());
            for high in [0x10_0000_u64, 0x1_0000_0000] {
                let mut invalid = bytes;
                write(&mut invalid, offset, &high.to_le_bytes());
                assert_eq!(pvh_memory_map(&invalid), Err(PvhError::UnsupportedBootData));
            }
        }
    }

    #[test]
    fn rejects_a_table_without_ram() {
        let reserved = entry(0, 0x1000, 2);
        assert_eq!(ram_from_pvh(&reserved, 1).err(), Some(PvhError::NoRam));
    }

    #[test]
    fn rejects_bad_header_fields_and_table_extents() {
        assert_eq!(pvh_memory_map(&[0; 40]), Err(PvhError::Truncated));
        assert_eq!(
            pvh_memory_map(&[0; HEADER_SIZE]),
            Err(PvhError::InvalidMagic)
        );
        assert_eq!(
            pvh_memory_map(&header(0, 1)),
            Err(PvhError::InvalidTableAddress)
        );
        assert_eq!(
            pvh_memory_map(&header(u64::MAX - 10, 1)),
            Err(PvhError::InvalidTableAddress)
        );
        for count in [0, 129] {
            assert_eq!(
                pvh_memory_map(&header(0x15c8, count)),
                Err(PvhError::InvalidEntryCount)
            );
        }
        let mut bytes = header(0x15c8, 1);
        write(&mut bytes, 4, &2_u32.to_le_bytes());
        assert_eq!(pvh_memory_map(&bytes), Err(PvhError::UnsupportedVersion));
        write(&mut bytes, 4, &VERSION.to_le_bytes());
        write(&mut bytes, 52, &1_u32.to_le_bytes());
        assert_eq!(pvh_memory_map(&bytes), Err(PvhError::NonzeroReserved));
    }

    #[test]
    fn rejects_invalid_entries() {
        let mut reserved = entry(0x1000, 0x1000, 2);
        write(&mut reserved, 20, &1_u32.to_le_bytes());
        assert_eq!(
            ram_from_pvh(&reserved, 1).err(),
            Some(PvhError::NonzeroReserved)
        );
        assert_eq!(
            ram_from_pvh(&entry(0x1000, 0, 1), 1).err(),
            Some(PvhError::InvalidRange)
        );
        assert_eq!(
            ram_from_pvh(&entry(u64::MAX - 7, 8, 2), 1).err(),
            Some(PvhError::InvalidRange)
        );
        assert_eq!(
            ram_from_pvh(&entry(0x1000, 0x1000, 1), 2).err(),
            Some(PvhError::Truncated)
        );
        assert_eq!(
            ram_from_pvh(&[], usize::MAX).err(),
            Some(PvhError::InvalidEntryCount)
        );
        let overlap = [entry(0x1000, 0x2000, 1), entry(0x2000, 0x2000, 1)].concat();
        assert_eq!(
            ram_from_pvh(&overlap, 2).err(),
            Some(PvhError::OverlappingRam)
        );
    }

    #[test]
    fn rejects_ram_conflicts_in_either_order_including_unknown_types() {
        let ram = entry(0x1000, 0x1000, 1);
        for other in [
            entry(0, 0x1001, 2),
            entry(0x1fff, 2, 3),
            entry(0x1800, 1, 0),
            entry(0x1000, 0x1000, u32::MAX),
            entry(0, 0x3000, 2),
        ] {
            for entries in [[ram, other], [other, ram]] {
                assert_eq!(
                    ram_from_pvh(&entries.concat(), 2).err(),
                    Some(PvhError::OverlappingRam)
                );
            }
        }
    }

    #[test]
    fn checks_only_declared_entries_and_allows_touching_boundaries() {
        let entries = [
            entry(0x2000, 0x100, 2),
            entry(0x1_0000_0000, 0x1000, 1),
            entry(0x1000, 0x1000, 1),
            entry(0x800, 0x800, 2),
            entry(0, 0x1000, 3),
            entry(0x1000, 1, 2),
        ]
        .concat();
        let ram = ram_from_pvh(&entries, 5).expect("only non-RAM entries overlap");
        assert_eq!(ram.ranges().count(), 2);
        assert_eq!(ram.ranges().last(), PhysRange::new(0x1000, 0x1000));
        assert_eq!(
            ram_from_pvh(&entries, 6).err(),
            Some(PvhError::OverlappingRam)
        );
    }

    #[test]
    fn keeps_64_bit_ram_addresses_and_skips_other_kinds() {
        let bytes = [
            entry(0x0001_0000_0000, 0x1000, 1),
            entry(0x8000, 0x4000, u32::MAX),
        ]
        .concat();
        let ram = ram_from_pvh(&bytes, 2).expect("valid RAM and unknown kind");
        let ranges = ram
            .ranges()
            .map(|range| (range.base(), range.size()))
            .collect::<Vec<_>>();
        assert_eq!(ranges, [(0x0001_0000_0000, 0x1000)]);
    }
}
