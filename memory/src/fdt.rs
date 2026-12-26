// SPDX-License-Identifier: GPL-3.0-or-later

//! Reads the installed RAM ranges from the QEMU flattened devicetree.

use core::ops::Range;

use super::{DisjointRanges, FirmwareBytes, PhysRange, ReportedRam, Reservations};

const HEADER_SIZE: usize = 40;
const MAX_BLOB_SIZE: usize = 2 * 1024 * 1024;
const MAX_PROPERTY_NAME: usize = 31;
const FDT_MAGIC: u32 = 0xd00d_feed;
const FDT_BEGIN_NODE: u32 = 1;
const FDT_END_NODE: u32 = 2;
const FDT_PROP: u32 = 3;
const FDT_NOP: u32 = 4;
const FDT_END: u32 = 9;

/// Why a flattened devicetree could not supply an installed RAM report.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FdtError {
    /// The magic, version, block layout or reservation list is invalid for this boot path.
    InvalidHeader,
    /// A structure token, property or node boundary is malformed.
    InvalidStructure,
    /// The root address or size cell count is outside the supported widths.
    UnsupportedCells,
    /// The handoff needs reservation handling beyond this boot profile.
    UnsupportedReservations,
    /// A RAM node or range is invalid, overlaps an earlier range or exceeds capacity.
    InvalidMemory,
    /// The blob supplied no enabled RAM ranges.
    NoRam,
}

/// Decodes the installed RAM described by the root memory nodes.
///
/// The supported QEMU trees declare the address and size cell widths at the root.
/// Missing widths use the Devicetree client defaults of two address cells and one size cell.
/// The report carries physical ranges in firmware order. Use [`read_fdt`] to
/// retain both the header and the static device-tree reservations.
///
/// # Errors
///
/// Rejects blobs outside the supported v17 layout, malformed structure or RAM
/// nodes, unsupported cell widths, initrds and invalid ranges. The reservation
/// and installed RAM lists each hold up to 256 nonempty, disjoint ranges.
/// Reservations requiring dynamic placement or address translation are unsupported.
pub fn ram_from_fdt(bytes: &(impl FirmwareBytes + ?Sized)) -> Result<ReportedRam, FdtError> {
    read_fdt(bytes, &mut Reservations::default())
}

/// Read installed RAM and collect firmware reservations for frame discovery.
///
/// The caller supplies scratch space to avoid copying another range array
/// through every boot stack frame. Only use the reservations on success.
///
/// # Errors
///
/// As for [`ram_from_fdt`].
pub fn read_fdt(
    bytes: &(impl FirmwareBytes + ?Sized),
    reserved: &mut Reservations,
) -> Result<ReportedRam, FdtError> {
    reserved.0.count = 0;
    let (structure, strings) = read_header(bytes, &mut reserved.0)?;
    let mut cursor = Cursor::new(bytes, structure);
    let mut report = DisjointRanges::new();
    let mut root = Root::default();
    let mut memory = None;
    let mut depth = 0usize;
    let mut saw_root = false;
    let mut saw_reserved = false;
    let mut accepts_properties = false;

    loop {
        match cursor.token()? {
            FDT_BEGIN_NODE => {
                let name = cursor.c_string()?;
                cursor.align()?;
                if depth == 0 {
                    if saw_root || !name.is_empty() {
                        return Err(FdtError::InvalidStructure);
                    }
                    saw_root = true;
                } else if depth == 1 && is_memory_name(bytes, &name) {
                    memory = Some(MemoryNode::default());
                } else if depth == 1 && reserved_parent(bytes, &name)? {
                    if saw_reserved {
                        return Err(FdtError::InvalidStructure);
                    }
                    saw_reserved = true;
                    cursor.reserved_memory(&strings, &root, &mut reserved.0)?;
                    // This consumes the subtree including its closing token.
                    accepts_properties = false;
                    continue;
                }
                depth += 1;
                accepts_properties = true;
            }
            FDT_END_NODE => {
                if depth == 0 {
                    return Err(FdtError::InvalidStructure);
                }
                if depth == 2
                    && let Some(node) = memory.take()
                {
                    node.report(bytes, &root, &mut report)?;
                }
                depth -= 1;
                accepts_properties = false;
            }
            FDT_PROP => {
                if !accepts_properties {
                    return Err(FdtError::InvalidStructure);
                }
                let (name, value) = cursor.property(&strings)?;
                if depth == 1 {
                    root.property(bytes, &name, value)?;
                } else if depth == 2
                    && let Some(node) = memory.as_mut()
                {
                    node.property(bytes, &name, value)?;
                }
            }
            FDT_END if saw_root && depth == 0 && cursor.pos == cursor.end => break,
            _ => return Err(FdtError::InvalidStructure),
        }
    }

    if report.ranges().next().is_none() {
        return Err(FdtError::NoRam);
    }
    Ok(ReportedRam(report))
}

fn read_header(
    bytes: &(impl FirmwareBytes + ?Sized),
    reserved: &mut DisjointRanges,
) -> Result<(Range<usize>, Range<usize>), FdtError> {
    // Take one bounded snapshot. A partial header cannot supply fields,
    // even if the missing byte belongs to a field we do not interpret.
    let prefix = bytes
        .array::<HEADER_SIZE>(0)
        .ok_or(FdtError::InvalidHeader)?;
    let field = |offset| {
        prefix
            .as_slice()
            .array(offset)
            .map(u32::from_be_bytes)
            .ok_or(FdtError::InvalidHeader)
    };
    let offset = |at| usize::try_from(field(at)?).map_err(|_| FdtError::InvalidHeader);
    if field(0)? != FDT_MAGIC {
        return Err(FdtError::InvalidHeader);
    }
    // DTSpec §5.1–2. Version 17 specifies 16 as its oldest compatible
    // version. Later producers may retain the v17 layout and require v17.
    let version = field(20)?;
    let oldest_compatible = field(24)?;
    if !matches!((version, oldest_compatible), (17.., 16) | (18.., 17)) {
        return Err(FdtError::InvalidHeader);
    }
    let total = offset(4)?;
    let structure = offset(8)?;
    let strings = offset(12)?;
    let reserve = offset(16)?;
    let structure_size = offset(36)?;
    let structure_end = structure
        .checked_add(structure_size)
        .ok_or(FdtError::InvalidHeader)?;
    let strings_end = strings
        .checked_add(offset(32)?)
        .ok_or(FdtError::InvalidHeader)?;
    if total > bytes.len()
        || total > MAX_BLOB_SIZE
        || reserve < HEADER_SIZE
        || !reserve.is_multiple_of(8)
        || !structure.is_multiple_of(4)
        || !structure_size.is_multiple_of(4)
        || strings < structure_end
        || total < strings_end
    {
        return Err(FdtError::InvalidHeader);
    }
    reservations(Cursor::new(bytes, reserve..structure), reserved)
        .map_err(|_| FdtError::InvalidHeader)?;
    Ok((structure..structure_end, strings..strings_end))
}

// DTSpec v0.4 §5.3.2. The reservation block uses 64-bit pairs regardless
// of the root cell widths. Stop at the first zero pair, before any padding.
fn reservations(
    mut cursor: Cursor<'_, impl FirmwareBytes + ?Sized>,
    reserved: &mut DisjointRanges,
) -> Result<(), FdtError> {
    loop {
        let base = u64::from_be_bytes(cursor.field()?);
        let size = u64::from_be_bytes(cursor.field()?);
        if (base, size) == (0, 0) {
            return Ok(());
        }
        let range = PhysRange::new(base, size).ok_or(FdtError::InvalidHeader)?;
        if !reserved.push(range) {
            return Err(FdtError::InvalidHeader);
        }
    }
}

struct Cursor<'a, B: ?Sized> {
    bytes: &'a B,
    pos: usize,
    end: usize,
}

impl<'a, B: FirmwareBytes + ?Sized> Cursor<'a, B> {
    const fn new(bytes: &'a B, range: Range<usize>) -> Self {
        Self {
            bytes,
            pos: range.start,
            end: range.end,
        }
    }

    fn take(&mut self, size: usize) -> Result<Range<usize>, FdtError> {
        let next = self
            .pos
            .checked_add(size)
            .filter(|&next| next <= self.end)
            .ok_or(FdtError::InvalidStructure)?;
        let range = self.pos..next;
        self.pos = next;
        Ok(range)
    }

    fn field<const N: usize>(&mut self) -> Result<[u8; N], FdtError> {
        let range = self.take(N)?;
        self.bytes
            .array(range.start)
            .ok_or(FdtError::InvalidStructure)
    }

    fn word(&mut self) -> Result<u32, FdtError> {
        self.field().map(u32::from_be_bytes)
    }

    fn token(&mut self) -> Result<u32, FdtError> {
        loop {
            let token = self.word()?;
            if token != FDT_NOP {
                return Ok(token);
            }
        }
    }

    fn property(
        &mut self,
        strings: &Range<usize>,
    ) -> Result<(Range<usize>, Range<usize>), FdtError> {
        let size = usize::try_from(self.word()?).map_err(|_| FdtError::InvalidStructure)?;
        let name = property_name(self.bytes, strings, self.word()?)?;
        let value = self.take(size)?;
        self.align()?;
        if equals(self.bytes, &name, b"linux,initrd-start")
            || equals(self.bytes, &name, b"linux,initrd-end")
        {
            return Err(FdtError::UnsupportedReservations);
        }
        Ok((name, value))
    }

    // DTSpec v0.4 §3.5. Accept only the identity mapping with explicit
    // widths matching the root. No address translation or dynamic placement.
    fn reserved_memory(
        &mut self,
        strings: &Range<usize>,
        root: &Root,
        reserved: &mut DisjointRanges,
    ) -> Result<(), FdtError> {
        let mut widths = Root::default();
        let mut ranges = None;
        let mut token = self.token()?;
        while token == FDT_PROP {
            let (name, value) = self.property(strings)?;
            if equals(self.bytes, &name, b"ranges") {
                set_once(&mut ranges, value)?;
            } else {
                widths.property(self.bytes, &name, value)?;
            }
            token = self.token()?;
        }
        if !ranges.is_some_and(|value| value.is_empty())
            || widths.address != Some(root.address.unwrap_or(Cells::Two))
            || widths.size != Some(root.size.unwrap_or(Cells::One))
        {
            return Err(FdtError::UnsupportedReservations);
        }

        while token == FDT_BEGIN_NODE {
            if self.c_string()?.is_empty() {
                return Err(FdtError::InvalidStructure);
            }
            self.align()?;
            let mut reg = None;
            loop {
                match self.token()? {
                    FDT_END_NODE => break,
                    FDT_PROP => {
                        let (name, value) = self.property(strings)?;
                        if equals(self.bytes, &name, b"reg") {
                            set_once(&mut reg, value)?;
                        }
                    }
                    _ => return Err(FdtError::InvalidStructure),
                }
            }
            // A static reg takes precedence over size. Withhold all listed
            // spans, even for a disabled device or a reusable pool.
            let reg = reg.ok_or(FdtError::UnsupportedReservations)?;
            root.read_ranges(self.bytes, reg, reserved)?;
            token = self.token()?;
        }
        if token != FDT_END_NODE {
            return Err(FdtError::InvalidStructure);
        }
        Ok(())
    }

    fn c_string(&mut self) -> Result<Range<usize>, FdtError> {
        let start = self.pos;
        for pos in start..self.end {
            let byte = self.bytes.byte(pos).ok_or(FdtError::InvalidStructure)?;
            if byte == 0 {
                self.pos = pos + 1;
                return Ok(start..pos);
            }
        }
        self.pos = self.end;
        Err(FdtError::InvalidStructure)
    }

    fn align(&mut self) -> Result<(), FdtError> {
        let padding = (4 - self.pos % 4) % 4;
        // QEMU's DTB can retain old bytes in property padding. Skip the
        // bounded padding without treating its contents as tokens.
        self.take(padding).map(|_| ())
    }
}

fn property_name(
    bytes: &(impl FirmwareBytes + ?Sized),
    strings: &Range<usize>,
    relative: u32,
) -> Result<Range<usize>, FdtError> {
    let relative = usize::try_from(relative).map_err(|_| FdtError::InvalidStructure)?;
    let start = strings
        .clone()
        .nth(relative)
        .ok_or(FdtError::InvalidStructure)?;
    let end = start.saturating_add(MAX_PROPERTY_NAME + 1).min(strings.end);
    let name = Cursor::new(bytes, start..end).c_string()?;
    if name.is_empty() {
        return Err(FdtError::InvalidStructure);
    }
    Ok(name)
}

fn equals(bytes: &(impl FirmwareBytes + ?Sized), range: &Range<usize>, expected: &[u8]) -> bool {
    range.len() == expected.len()
        && range
            .clone()
            .zip(expected)
            .all(|(offset, &byte)| bytes.byte(offset) == Some(byte))
}

fn is_memory_name(bytes: &(impl FirmwareBytes + ?Sized), name: &Range<usize>) -> bool {
    equals(bytes, name, b"memory")
        || (name.len() > b"memory@".len()
            && equals(
                bytes,
                &(name.start..name.start + b"memory@".len()),
                b"memory@",
            ))
}

// DTSpec §3.5 gives the root container no unit address. Do not silently
// skip a misspelt container that could hold real exclusions.
fn reserved_parent(
    bytes: &(impl FirmwareBytes + ?Sized),
    name: &Range<usize>,
) -> Result<bool, FdtError> {
    let prefix = b"reserved-memory@";
    if name.len() >= prefix.len() && equals(bytes, &(name.start..name.start + prefix.len()), prefix)
    {
        return Err(FdtError::InvalidStructure);
    }
    Ok(equals(bytes, name, b"reserved-memory"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cells {
    One,
    Two,
}

impl Cells {
    fn from_property(
        bytes: &(impl FirmwareBytes + ?Sized),
        value: Range<usize>,
    ) -> Result<Self, FdtError> {
        match Cursor::new(bytes, value).word()? {
            1 => Ok(Self::One),
            2 => Ok(Self::Two),
            _ => Err(FdtError::UnsupportedCells),
        }
    }

    fn read(self, cursor: &mut Cursor<'_, impl FirmwareBytes + ?Sized>) -> Result<u64, FdtError> {
        match self {
            Self::One => cursor.word().map(u64::from),
            Self::Two => cursor.field().map(u64::from_be_bytes),
        }
    }
}

#[derive(Default)]
struct Root {
    address: Option<Cells>,
    size: Option<Cells>,
}

impl Root {
    fn property(
        &mut self,
        bytes: &(impl FirmwareBytes + ?Sized),
        name: &Range<usize>,
        value: Range<usize>,
    ) -> Result<(), FdtError> {
        let slot = if equals(bytes, name, b"#address-cells") {
            &mut self.address
        } else if equals(bytes, name, b"#size-cells") {
            &mut self.size
        } else {
            return Ok(());
        };
        if value.len() != 4 {
            return Err(FdtError::InvalidStructure);
        }
        set_once(slot, Cells::from_property(bytes, value)?)
    }
}

#[derive(Default)]
struct MemoryNode {
    device_type: Option<Range<usize>>,
    status: Option<Range<usize>>,
    reg: Option<Range<usize>>,
}

impl MemoryNode {
    fn property(
        &mut self,
        bytes: &(impl FirmwareBytes + ?Sized),
        name: &Range<usize>,
        value: Range<usize>,
    ) -> Result<(), FdtError> {
        let slot = if equals(bytes, name, b"device_type") {
            &mut self.device_type
        } else if equals(bytes, name, b"status") {
            &mut self.status
        } else if equals(bytes, name, b"reg") {
            &mut self.reg
        } else {
            return Ok(());
        };
        set_once(slot, value)
    }

    fn report(
        self,
        bytes: &(impl FirmwareBytes + ?Sized),
        root: &Root,
        report: &mut DisjointRanges,
    ) -> Result<(), FdtError> {
        if let Some(value) = self.status {
            let mut cursor = Cursor::new(bytes, value);
            let status = cursor.c_string()?;
            if status.is_empty() || cursor.pos != cursor.end {
                return Err(FdtError::InvalidStructure);
            }
            if !equals(bytes, &status, b"okay") {
                return Ok(());
            }
        }
        if !self
            .device_type
            .is_some_and(|value| equals(bytes, &value, b"memory\0"))
        {
            return Err(FdtError::InvalidMemory);
        }
        let reg = self.reg.ok_or(FdtError::InvalidMemory)?;
        root.read_ranges(bytes, reg, report)
    }
}

impl Root {
    fn read_ranges(
        &self,
        bytes: &(impl FirmwareBytes + ?Sized),
        reg: Range<usize>,
        report: &mut DisjointRanges,
    ) -> Result<(), FdtError> {
        // DTSpec §2.3.5 specifies client defaults for an omitted property.
        // An explicitly unsupported width already failed in Root::property.
        let address_cells = self.address.unwrap_or(Cells::Two);
        let size_cells = self.size.unwrap_or(Cells::One);
        if reg.is_empty() {
            return Err(FdtError::InvalidMemory);
        }
        let mut cursor = Cursor::new(bytes, reg);
        while cursor.pos < cursor.end {
            let base = address_cells.read(&mut cursor)?;
            let size = size_cells.read(&mut cursor)?;
            let range = PhysRange::new(base, size).ok_or(FdtError::InvalidMemory)?;
            if !report.push(range) {
                return Err(FdtError::InvalidMemory);
            }
        }
        Ok(())
    }
}

fn set_once<T>(slot: &mut Option<T>, value: T) -> Result<(), FdtError> {
    if slot.replace(value).is_some() {
        return Err(FdtError::InvalidStructure);
    }
    Ok(())
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "invalid fixtures must fail the test")]
mod tests {
    mod reserved;

    use std::{vec, vec::Vec};

    use super::*;

    fn header(
        bytes: &(impl FirmwareBytes + ?Sized),
    ) -> Result<(Range<usize>, Range<usize>), FdtError> {
        read_header(bytes, &mut DisjointRanges::new())
    }

    #[derive(Default)]
    struct Fixture {
        structure: Vec<u8>,
        strings: Vec<u8>,
    }

    impl Fixture {
        fn root(address: u32, size: u32) -> Self {
            let mut fixture = Self::default();
            fixture.node("");
            fixture.property("#address-cells", &address.to_be_bytes());
            fixture.property("#size-cells", &size.to_be_bytes());
            fixture
        }

        fn word(&mut self, value: u32) {
            self.structure.extend_from_slice(&value.to_be_bytes());
        }

        fn pad(&mut self) {
            self.structure
                .resize(self.structure.len().next_multiple_of(4), 0);
        }

        fn node(&mut self, name: &str) {
            self.word(FDT_BEGIN_NODE);
            self.structure.extend_from_slice(name.as_bytes());
            self.structure.push(0);
            self.pad();
        }

        fn property(&mut self, name: &str, value: &[u8]) {
            self.word(FDT_PROP);
            self.word(u32::try_from(value.len()).expect("fixture property fits"));
            self.word(u32::try_from(self.strings.len()).expect("fixture strings fit"));
            self.strings.extend_from_slice(name.as_bytes());
            self.strings.push(0);
            self.structure.extend_from_slice(value);
            self.pad();
        }

        fn memory(&mut self, name: &str, cells: &[u32]) {
            self.node(name);
            // Deliberately put reg before device_type.
            let reg: Vec<_> = cells.iter().flat_map(|cell| cell.to_be_bytes()).collect();
            self.property("reg", &reg);
            self.property("device_type", b"memory\0");
            self.word(FDT_END_NODE);
        }

        fn finish(self) -> Vec<u8> {
            self.finish_with_padding(0)
        }

        fn finish_with_padding(mut self, padding: usize) -> Vec<u8> {
            self.word(FDT_END_NODE);
            self.word(FDT_END);
            let structure = HEADER_SIZE + 16 + padding;
            let strings = structure + self.structure.len() + padding;
            let total = strings + self.strings.len();
            let mut blob = vec![0; structure];
            for (offset, value) in [
                (0, FDT_MAGIC),
                (4, word(total)),
                (8, word(structure)),
                (12, word(strings)),
                (16, word(HEADER_SIZE)),
                (20, 17),
                (24, 16),
                (32, word(self.strings.len())),
                (36, word(self.structure.len())),
            ] {
                write_word(&mut blob, offset, value);
            }
            blob.extend(self.structure);
            blob.resize(strings, 0);
            blob.extend(self.strings);
            blob
        }
    }

    fn word(value: usize) -> u32 {
        u32::try_from(value).expect("fixture fits in a u32")
    }

    fn write_word(bytes: &mut [u8], offset: usize, value: u32) {
        bytes
            .get_mut(offset..offset + 4)
            .expect("fixture field exists")
            .copy_from_slice(&value.to_be_bytes());
    }

    fn ranges(blob: &[u8]) -> Vec<(u64, u64)> {
        ram_from_fdt(blob)
            .expect("valid memory report")
            .ranges()
            .map(|range| (range.base(), range.size()))
            .collect()
    }

    fn qemu_fixture() -> Vec<u8> {
        let mut fixture = Fixture::root(2, 2);
        fixture.memory("memory@40000000", &[0, 0x4000_0000, 0, 0x2000_0000]);
        fixture.finish()
    }

    struct Missing<'a>(&'a [u8], usize);
    impl FirmwareBytes for Missing<'_> {
        fn len(&self) -> usize {
            self.0.len()
        }
        fn byte(&self, offset: usize) -> Option<u8> {
            self.0.get(offset).copied().filter(|_| offset != self.1)
        }
    }

    fn with_reservations(entries: &[(u64, u64)]) -> Vec<u8> {
        let mut fixture = Fixture::root(1, 1);
        fixture.memory("memory@0", &[0, 0x4000]);
        let mut blob = fixture.finish_with_padding(entries.len() * 16);
        let slots = blob.get_mut(HEADER_SIZE..).expect("reservation block");
        for (slot, (base, size)) in slots.chunks_exact_mut(16).zip(entries) {
            let (address, length) = slot.split_at_mut(8);
            address.copy_from_slice(&base.to_be_bytes());
            length.copy_from_slice(&size.to_be_bytes());
        }
        blob
    }

    #[test]
    fn a_late_header_reservation_removes_its_whole_frame() {
        let mut reserved = Reservations::default();
        let blob = with_reservations(&[(0, 1), (0x2fff, 1)]);
        let ram = read_fdt(blob.as_slice(), &mut reserved).expect("reserved pages");
        let pages = ram
            .frame_runs(&reserved, 0x1000, 0x1000, 0x4000)
            .expect("valid image");
        assert_eq!(
            pages.collect::<Vec<_>>(),
            [PhysRange::new(0x3000, 4096).expect("page")]
        );
        let empty = with_reservations(&[]);
        let ram = read_fdt(empty.as_slice(), &mut reserved).expect("no reservations");
        assert!(ram.frame_runs(&reserved, 0, 1, 0x4000).is_some());
    }

    #[test]
    fn refuses_unsupported_reservations_without_confusing_nested_names() {
        let mut fixture = Fixture::root(1, 1);
        fixture.memory("memory@0", &[0, 4096]);
        fixture.node("bus");
        fixture.node("reserved-memory");
        fixture.word(FDT_END_NODE);
        fixture.word(FDT_END_NODE);
        assert_eq!(ranges(&fixture.finish()), [(0, 4096)]);

        for property in [None, Some("linux,initrd-start"), Some("linux,initrd-end")] {
            let mut fixture = Fixture::root(1, 1);
            fixture.memory("memory@0", &[0, 4096]);
            if let Some(name) = property {
                fixture.node("chosen");
                fixture.property(name, &32u32.to_be_bytes());
            } else {
                fixture.node("reserved-memory");
            }
            fixture.word(FDT_END_NODE);
            assert_eq!(
                ram_from_fdt(fixture.finish().as_slice()).err(),
                Some(FdtError::UnsupportedReservations)
            );
        }
    }

    #[test]
    fn validates_reservations_separately_from_installed_ram() {
        let blob = with_reservations(&[
            (0x1000, 0x1000),
            (0, 0x1000),
            (0x1_0000_0000, 0x1_0000_0000),
            (0, 0),
            (u64::MAX, 1),
        ]);
        assert_eq!(ranges(&blob), [(0, 0x4000)]);
        for offset in HEADER_SIZE..HEADER_SIZE + 64 {
            assert_eq!(
                header(&Missing(&blob, offset)),
                Err(FdtError::InvalidHeader)
            );
        }
    }

    #[test]
    fn rejects_bad_reservations_even_before_a_valid_terminator() {
        for entries in [
            [(0, 1), (1, 0)],
            [(u64::MAX, 1), (0, 0)],
            [(0x1000, 0x1000), (0, 0x1001)],
            [(0, 0x1_0000_0001), (0x1_0000_0000, 1)],
        ] {
            let blob = with_reservations(&entries);
            assert_eq!(header(blob.as_slice()), Err(FdtError::InvalidHeader));
        }
    }

    #[test]
    fn bounds_the_reservation_count_independently_of_the_ram_count() {
        let mut entries: Vec<_> = (0..256).map(|base| (base, 1)).collect();
        assert_eq!(ranges(&with_reservations(&entries)), [(0, 0x4000)]);
        entries.push((256, 1));
        assert_eq!(
            header(with_reservations(&entries).as_slice()),
            Err(FdtError::InvalidHeader)
        );
    }

    #[test]
    fn rejects_every_truncated_header_and_unreadable_header_byte() {
        let blob = qemu_fixture();
        for offset in 0..40 {
            let prefix = blob.get(..offset).expect("fixture contains a v17 header");
            assert_eq!(header(prefix), Err(FdtError::InvalidHeader));
            assert_eq!(
                header(&Missing(&blob, offset)),
                Err(FdtError::InvalidHeader)
            );
        }
    }

    #[test]
    fn cursor_consumes_one_terminator_and_bounds_two_cell_reads() {
        let bytes = b"\0ab\0\x01\x23\x45\x67\x89\xab\xcd\xef";
        let mut cursor = Cursor::new(bytes.as_slice(), 0..bytes.len());
        assert_eq!(cursor.c_string(), Ok(0..0));
        assert_eq!(cursor.c_string(), Ok(1..3));
        assert_eq!(Cells::Two.read(&mut cursor), Ok(0x0123_4567_89ab_cdef));
        assert_eq!(cursor.pos, bytes.len());
        let mut partial = Cursor::new(bytes.as_slice(), 4..11);
        assert_eq!(
            Cells::Two.read(&mut partial),
            Err(FdtError::InvalidStructure)
        );
        assert_eq!(partial.pos, 4);
    }

    #[test]
    fn accepts_newer_headers_compatible_with_the_v17_layout() {
        let mut blob = qemu_fixture();
        for (version, oldest) in [(17, 16), (18, 16), (18, 17)] {
            write_word(&mut blob, 20, version);
            write_word(&mut blob, 24, oldest);
            assert_eq!(ranges(&blob), [(0x4000_0000, 0x2000_0000)]);
        }
        for (version, oldest) in [(16, 16), (17, 15), (17, 17), (18, 18), (18, 19)] {
            write_word(&mut blob, 20, version);
            write_word(&mut blob, 24, oldest);
            assert_eq!(
                ram_from_fdt(blob.as_slice()).err(),
                Some(FdtError::InvalidHeader)
            );
        }
    }

    #[test]
    fn defaults_only_the_cell_widths_omitted_at_the_root() {
        let mut fixture = Fixture::default();
        fixture.node("");
        fixture.memory("memory@100000000", &[1, 0, 0x1000]);
        assert_eq!(ranges(&fixture.finish()), [(0x1_0000_0000, 0x1000)]);

        let mut fixture = Fixture::default();
        fixture.node("");
        fixture.property("#address-cells", &1u32.to_be_bytes());
        fixture.memory("memory@0", &[0, 0x1000]);
        assert_eq!(ranges(&fixture.finish()), [(0, 0x1000)]);

        let mut fixture = Fixture::default();
        fixture.node("");
        fixture.property("#size-cells", &2u32.to_be_bytes());
        fixture.memory("memory@0", &[0, 0, 1, 0]);
        assert_eq!(ranges(&fixture.finish()), [(0, 0x1_0000_0000)]);
    }

    #[test]
    fn reads_every_tuple_and_root_memory_node_without_interpreting_pci_cells() {
        let mut fixture = Fixture::root(2, 2);
        fixture.word(FDT_NOP);
        fixture.node("pcie@10000000");
        fixture.property("#address-cells", &3u32.to_be_bytes());
        fixture.memory("memory@40000000", &[0, 0x4000_0000, 0, 0x1000]);
        fixture.word(FDT_END_NODE);
        fixture.memory(
            "memory@40000000",
            &[0, 0x4000_0000, 0, 0x2000_0000, 1, 0, 0, 0x4000],
        );
        fixture.memory("memory@80000000", &[0, 0x8000_0000, 0, 0x8000]);
        assert_eq!(
            ranges(&fixture.finish()),
            [
                (0x4000_0000, 0x2000_0000),
                (0x1_0000_0000, 0x4000),
                (0x8000_0000, 0x8000),
            ]
        );
    }

    #[test]
    fn reads_one_cell_tuples_and_skips_disabled_memory() {
        let mut fixture = Fixture::root(1, 1);
        fixture.node("memory@10000000");
        fixture.property("status", b"disabled\0");
        fixture.word(FDT_END_NODE);
        fixture.memory("memory@40000000", &[0x4000_0000, 0x2000_0000]);
        assert_eq!(ranges(&fixture.finish()), [(0x4000_0000, 0x2000_0000)]);
    }

    #[test]
    fn applies_late_status_before_reporting_adjacent_banks_in_firmware_order() {
        let mut fixture = Fixture::root(1, 1);
        for (name, base, status) in [
            ("memory@3000", 0x3000_u32, b"disabled\0".as_slice()),
            ("memory@2000", 0x2000, b"okay\0"),
            ("memory@1000", 0x1000, b"okay\0"),
            ("memory@0", 0, b"fail\0"),
        ] {
            fixture.node(name);
            fixture.property("device_type", b"memory\0");
            let reg = [base.to_be_bytes(), 0x1000_u32.to_be_bytes()].concat();
            fixture.property("reg", &reg);
            fixture.property("status", status);
            fixture.word(FDT_END_NODE);
        }
        assert_eq!(
            ranges(&fixture.finish()),
            [(0x2000, 0x1000), (0x1000, 0x1000)]
        );
    }

    #[test]
    fn skips_nonzero_property_padding_as_in_qemu() {
        let mut fixture = Fixture::root(2, 2);
        fixture.property("model", b"linux,dummy-virt\0");
        *fixture.structure.last_mut().expect("model leaves padding") = 2;
        fixture.memory("memory@40000000", &[0, 0x4000_0000, 0, 0x2000_0000]);
        assert_eq!(ranges(&fixture.finish()), [(0x4000_0000, 0x2000_0000)]);
    }

    #[test]
    fn rejects_truncated_overlapping_and_unterminated_blocks() {
        let blob = qemu_fixture();
        let truncated = blob.get(..blob.len() - 1).expect("fixture is nonempty");
        assert_eq!(ram_from_fdt(truncated).err(), Some(FdtError::InvalidHeader));

        // A zero pair is readable in the blob, but cannot extend into the structure.
        for space in [0, 4, 8, 12] {
            let mut short = blob.clone();
            write_word(&mut short, 8, word(HEADER_SIZE + space));
            assert_eq!(header(short.as_slice()), Err(FdtError::InvalidHeader));
        }

        let mut overlap = blob.clone();
        write_word(&mut overlap, 12, word(HEADER_SIZE + 16));
        assert_eq!(
            ram_from_fdt(overlap.as_slice()).err(),
            Some(FdtError::InvalidHeader)
        );

        // A valid one-byte reservation uses all the space before the structure.
        let mut no_terminator = blob;
        write_word(&mut no_terminator, HEADER_SIZE + 12, 1);
        assert_eq!(
            ram_from_fdt(no_terminator.as_slice()).err(),
            Some(FdtError::InvalidHeader)
        );
    }

    #[test]
    fn checks_magic_alignment_and_extent_even_with_space_between_blocks() {
        let mut fixture = Fixture::root(1, 1);
        fixture.memory("memory@0", &[0, 0x1000]);
        let mut blob = fixture.finish_with_padding(8);
        write_word(&mut blob, 0, 0xd00d_feed);
        assert_eq!(ranges(&blob), [(0, 0x1000)]);
        // A later aligned start is legal when the terminator still fits.
        let mut later = blob.clone();
        write_word(&mut later, 16, word(HEADER_SIZE + 8));
        assert_eq!(ranges(&later), [(0, 0x1000)]);

        // A start inside the header is invalid even when the last two
        // header fields would form a valid base, with size 1 and a terminator.
        let mut early = blob.clone();
        write_word(&mut early, 16, word(HEADER_SIZE - 8));
        write_word(&mut early, HEADER_SIZE + 4, 1);
        assert_eq!(header(early.as_slice()), Err(FdtError::InvalidHeader));
        for (offset, value) in [
            (0, 0),
            (4, word(blob.len() - 1)),
            (8, word(HEADER_SIZE + 16 + 1)),
            (16, word(HEADER_SIZE + 1)),
            (36, 1),
        ] {
            let mut invalid = blob.clone();
            write_word(&mut invalid, offset, value);
            assert_eq!(
                ram_from_fdt(invalid.as_slice()).err(),
                Some(FdtError::InvalidHeader),
                "header field at offset {offset}"
            );
        }
    }

    #[test]
    fn limits_the_declared_blob_to_two_mib_even_when_more_bytes_are_readable() {
        let fixture = qemu_fixture();
        let limit = 2 * 1024 * 1024;
        let mut blob = vec![0; limit + 1];
        blob.get_mut(..fixture.len())
            .expect("fixture fits")
            .copy_from_slice(&fixture);
        write_word(&mut blob, 4, word(limit));
        assert_eq!(ranges(&blob), [(0x4000_0000, 0x2000_0000)]);
        write_word(&mut blob, 4, word(limit + 1));
        assert_eq!(
            ram_from_fdt(blob.as_slice()).err(),
            Some(FdtError::InvalidHeader)
        );
    }

    #[test]
    fn requires_a_single_unnamed_root_closed_before_the_end_token() {
        let mut named = Fixture::default();
        named.node("root");
        let mut repeated = Fixture::root(1, 1);
        repeated.word(FDT_END_NODE);
        repeated.node("");
        let mut unclosed = Fixture::root(1, 1);
        unclosed.node("bus");
        for fixture in [named, repeated, unclosed] {
            assert_eq!(
                ram_from_fdt(fixture.finish().as_slice()).err(),
                Some(FdtError::InvalidStructure)
            );
        }
    }

    #[test]
    fn a_string_terminator_beyond_the_field_is_never_consumed() {
        let bytes = b"name\0".as_slice();
        let mut cursor = Cursor::new(bytes, 0..4);
        assert_eq!(cursor.c_string(), Err(FdtError::InvalidStructure));
        assert_eq!(cursor.pos, 4);
        assert_eq!(Cursor::new(bytes, 0..5).c_string(), Ok(0..4));
    }

    #[test]
    fn status_is_exactly_one_nonempty_terminated_string() {
        for status in [b"\0".as_slice(), b"okay", b"okay\0extra\0", b"okay\0\0"] {
            let mut fixture = Fixture::root(1, 1);
            fixture.memory("memory@1000", &[0x1000, 0x1000]);
            fixture.node("memory@0");
            fixture.property("device_type", b"memory\0");
            fixture.property("reg", &[0, 0, 0, 0, 0, 0, 0x10, 0]);
            fixture.property("status", status);
            fixture.word(FDT_END_NODE);
            assert_eq!(
                ram_from_fdt(fixture.finish().as_slice()).err(),
                Some(FdtError::InvalidStructure)
            );
        }
    }

    #[test]
    fn a_unit_address_needs_at_least_one_character() {
        for (name, expected) in [
            (b"memory".as_slice(), true),
            (b"memory@", false),
            (b"memory@0", true),
            (b"memory-other", false),
        ] {
            assert_eq!(is_memory_name(name, &(0..name.len())), expected);
        }
    }

    #[test]
    fn checks_property_name_lengths_even_for_ignored_properties() {
        let blob = |length| {
            let mut fixture = Fixture::root(1, 1);
            fixture.property(&"x".repeat(length), &[]);
            fixture.memory("memory@0", &[0, 0x1000]);
            fixture.finish()
        };
        assert_eq!(ranges(&blob(31)), [(0, 0x1000)]);
        for length in [0, 32] {
            assert_eq!(
                ram_from_fdt(blob(length).as_slice()).err(),
                Some(FdtError::InvalidStructure)
            );
        }
    }

    #[test]
    fn rejects_invalid_property_offsets_and_unsupported_root_cells() {
        let mut bad_name = qemu_fixture();
        let first_name_offset = HEADER_SIZE + 16 + 8 + 8;
        let strings_size = u32::from_be_bytes(bad_name.as_slice().array(32).expect("strings size"));
        // The last terminator is present in RAM but outside the advertised block.
        let mut short = bad_name.clone();
        write_word(&mut short, 32, strings_size - 1);
        assert_eq!(
            ram_from_fdt(short.as_slice()).err(),
            Some(FdtError::InvalidStructure)
        );
        for offset in [strings_size, u32::MAX] {
            write_word(&mut bad_name, first_name_offset, offset);
            assert_eq!(
                ram_from_fdt(bad_name.as_slice()).err(),
                Some(FdtError::InvalidStructure)
            );
        }

        let mut unsupported = Fixture::root(3, 2);
        unsupported.memory("memory@40000000", &[0, 0, 0x4000_0000, 0, 0x1000]);
        assert_eq!(
            ram_from_fdt(unsupported.finish().as_slice()).err(),
            Some(FdtError::UnsupportedCells)
        );
    }

    #[test]
    fn rejects_partial_reg_tuples_and_overflowing_or_overlapping_ranges() {
        let mut incomplete = Fixture::root(2, 2);
        incomplete.memory("memory@40000000", &[0, 0x4000_0000, 0]);
        assert_eq!(
            ram_from_fdt(incomplete.finish().as_slice()).err(),
            Some(FdtError::InvalidStructure)
        );

        let mut overflowing = Fixture::root(2, 2);
        overflowing.memory(
            "memory@fffffffffffff000",
            &[u32::MAX, 0xffff_f000, 0, 0x1000],
        );
        assert_eq!(
            ram_from_fdt(overflowing.finish().as_slice()).err(),
            Some(FdtError::InvalidMemory)
        );

        let mut overlap = Fixture::root(1, 1);
        overlap.memory(
            "memory@40000000",
            &[0x4000_0000, 0x2000, 0x4000_1000, 0x2000],
        );
        assert_eq!(
            ram_from_fdt(overlap.finish().as_slice()).err(),
            Some(FdtError::InvalidMemory)
        );
    }
}
