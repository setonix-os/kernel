// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn cells(tree: &mut Fixture, name: &str, values: &[u32]) {
    let bytes: Vec<_> = values.iter().flat_map(|cell| cell.to_be_bytes()).collect();
    tree.property(name, &bytes);
}

fn parent(tree: &mut Fixture, address: u32, size: u32) {
    tree.node("reserved-memory");
    cells(tree, "#address-cells", &[address]);
    cells(tree, "#size-cells", &[size]);
    tree.property("ranges", &[]);
}

fn runs(blob: &[u8], ceiling: u64) -> Vec<(u64, u64)> {
    let mut reserved = Reservations::default();
    let ram = read_fdt(blob, &mut reserved).expect("static reservations");
    ram.frame_runs(&reserved, 0, 0x1000, ceiling)
        .expect("valid image")
        .map(|run| (run.base(), run.size()))
        .collect()
}

#[test]
fn late_children_withhold_every_touched_frame_alongside_the_header() {
    let mut tree = Fixture::root(1, 1);
    tree.memory("memory@0", &[0, 0x9000]);
    parent(&mut tree, 1, 1);
    tree.word(FDT_NOP);
    tree.node("pool@4000");
    tree.property("reusable", &[]);
    tree.word(FDT_NOP);
    cells(&mut tree, "reg", &[0x4000, 1, 0x6fff, 2]);
    tree.word(FDT_END_NODE);
    tree.node("buffer@2000");
    cells(&mut tree, "size", &[0x2000]);
    cells(&mut tree, "reg", &[0x2000, 1]);
    tree.property("status", b"disabled\0");
    tree.word(FDT_END_NODE);
    tree.word(FDT_END_NODE);
    let mut blob = tree.finish_with_padding(16);
    write_word(&mut blob, HEADER_SIZE + 4, 0x1000);
    write_word(&mut blob, HEADER_SIZE + 12, 1);
    assert_eq!(ranges(&blob), [(0, 0x9000)]);
    assert_eq!(
        runs(&blob, 0x9000),
        [(0x3000, 0x1000), (0x5000, 0x1000), (0x8000, 0x1000)]
    );
    write_word(&mut blob, HEADER_SIZE + 4, 0x7000);
    assert!(ram_from_fdt(blob.as_slice()).is_err());
}

#[test]
fn header_and_static_children_share_the_same_capacity() {
    let mut tree = Fixture::root(1, 1);
    tree.memory("memory@0", &[0, 0x3000]);
    parent(&mut tree, 1, 1);
    tree.node("pool@1000");
    cells(&mut tree, "reg", &[0x1000, 1]);
    tree.word(FDT_END_NODE);
    tree.word(FDT_END_NODE);
    let mut blob = tree.finish_with_padding(256 * 16);
    for index in 0..255 {
        write_word(
            &mut blob,
            HEADER_SIZE + index * 16 + 4,
            word(0x4000 + index),
        );
        write_word(&mut blob, HEADER_SIZE + index * 16 + 12, 1);
    }
    assert_eq!(runs(&blob, 0x3000), [(0x2000, 0x1000)]);
    // The header remains valid with one more record. The child no longer fits.
    write_word(&mut blob, HEADER_SIZE + 255 * 16 + 4, 0x5000);
    write_word(&mut blob, HEADER_SIZE + 255 * 16 + 12, 1);
    assert_eq!(
        ram_from_fdt(blob.as_slice()).err(),
        Some(FdtError::InvalidMemory)
    );
}

#[test]
fn honours_high_cells_and_resumes_root_memory_after_the_parent() {
    let mut tree = Fixture::root(2, 2);
    // A longer, unrelated name sharing the prefix has no unit address.
    tree.node("reserved-memory-info");
    tree.word(FDT_END_NODE);
    parent(&mut tree, 2, 2);
    tree.node("pool@100000000");
    cells(&mut tree, "reg", &[1, 0, 1, 0x1000]);
    tree.word(FDT_END_NODE);
    tree.word(FDT_END_NODE);
    tree.memory("memory@0", &[0, 0, 2, 0x2000]);
    assert_eq!(
        runs(&tree.finish(), 0x2_0000_2000),
        [(0x1000, 0xffff_f000), (0x2_0000_1000, 0x1000)]
    );
}

#[test]
fn requires_one_untranslated_parent_with_explicit_matching_cells() {
    let address = ("#address-cells", [2].as_slice());
    let size = ("#size-cells", [1].as_slice());
    let ranges = ("ranges", [].as_slice());
    for fields in [
        vec![address, size, ranges],
        vec![address, size],
        vec![address, ranges],
        vec![size, ranges],
        vec![address, size, ("ranges", [0, 0, 0, 1, 1].as_slice())],
        vec![("#address-cells", [1].as_slice()), size, ranges],
        vec![address, ("#size-cells", [2].as_slice()), ranges],
        vec![address, size, ranges, ranges],
        vec![address, size, ranges, address],
        vec![address, size, ranges, size],
    ] {
        let mut tree = Fixture::default();
        tree.node("");
        tree.memory("memory@0", &[0, 0, 0x3000]);
        tree.node("reserved-memory");
        for &(name, values) in &fields {
            cells(&mut tree, name, values);
        }
        tree.node("buffer@1000");
        cells(&mut tree, "reg", &[0, 0x1000, 1]);
        tree.word(FDT_END_NODE);
        tree.word(FDT_END_NODE);
        let blob = tree.finish();
        if fields == [address, size, ranges] {
            assert_eq!(runs(&blob, 0x3000), [(0x2000, 0x1000)]);
        } else {
            assert!(ram_from_fdt(blob.as_slice()).is_err(), "{fields:?}");
        }
    }
}

#[track_caller]
fn rejects_child(properties: impl FnOnce(&mut Fixture)) {
    let mut tree = Fixture::root(2, 1);
    tree.memory("memory@0", &[0, 0, 0x4000]);
    parent(&mut tree, 2, 1);
    tree.node("pool@1000");
    properties(&mut tree);
    tree.word(FDT_END_NODE);
    tree.word(FDT_END_NODE);
    assert!(ram_from_fdt(tree.finish().as_slice()).is_err());
}

#[test]
fn rejects_ambiguous_children_and_invalid_tuples() {
    rejects_child(|tree| cells(tree, "size", &[1]));
    rejects_child(|tree| cells(tree, "reg", &[]));
    rejects_child(|tree| cells(tree, "reg", &[0, 0x1000, 1, 0]));
    rejects_child(|tree| cells(tree, "reg", &[0, 0x1000, 0]));
    rejects_child(|tree| cells(tree, "reg", &[u32::MAX, u32::MAX, 1]));
    rejects_child(|tree| cells(tree, "reg", &[0, 0x1000, 2, 0, 0x1001, 1]));
    rejects_child(|tree| {
        cells(tree, "reg", &[0, 0x1000, 1]);
        cells(tree, "reg", &[0, 0x2000, 1]);
    });
    rejects_child(|tree| {
        cells(tree, "reg", &[0, 0x1000, 1]);
        tree.node("nested");
        tree.word(FDT_END_NODE);
    });
}

#[test]
fn rejects_repeated_parents_even_with_disjoint_children() {
    let mut tree = Fixture::root(1, 1);
    tree.memory("memory@0", &[0, 0x4000]);
    for (name, base) in [("pool@1000", 0x1000), ("pool@2000", 0x2000)] {
        parent(&mut tree, 1, 1);
        tree.node(name);
        cells(&mut tree, "reg", &[base, 1]);
        tree.word(FDT_END_NODE);
        tree.word(FDT_END_NODE);
    }
    assert!(ram_from_fdt(tree.finish().as_slice()).is_err());
}

#[test]
fn rejects_ambiguous_names_and_properties_after_children() {
    for name in ["reserved-memory@", "reserved-memory@4000"] {
        let mut tree = Fixture::root(1, 1);
        tree.memory("memory@0", &[0, 0x4000]);
        tree.node(name);
        tree.word(FDT_END_NODE);
        assert_eq!(
            ram_from_fdt(tree.finish().as_slice()).err(),
            Some(FdtError::InvalidStructure)
        );
    }
    for child in ["", "pool@1000"] {
        let mut tree = Fixture::root(1, 1);
        tree.memory("memory@0", &[0, 0x4000]);
        parent(&mut tree, 1, 1);
        tree.word(FDT_NOP);
        tree.node(child);
        cells(&mut tree, "reg", &[0x1000, 1]);
        tree.word(FDT_END_NODE);
        if !child.is_empty() {
            tree.property("late", &[]);
        }
        tree.word(FDT_END_NODE);
        assert_eq!(
            ram_from_fdt(tree.finish().as_slice()).err(),
            Some(FdtError::InvalidStructure)
        );
    }
}
