use nds_nitro::{looks_like_nitro, write_file, NitroError, NitroFile, Signature};

#[test]
fn round_trips_blocks_and_reads_both_signature_orders() {
    let file = write_file(
        Signature(*b"RLCN"),
        0x0100,
        &[
            (Signature(*b"TTLP"), &[1, 2, 3, 4]),
            (Signature(*b"PMCP"), &[]),
        ],
    );
    assert!(looks_like_nitro(&file));
    let parsed = NitroFile::parse_expecting(&file, b"NCLR").unwrap();
    assert_eq!(parsed.blocks.len(), 2);
    assert_eq!(parsed.block(b"PLTT").unwrap().payload, &[1, 2, 3, 4]);
    assert!(parsed.slack().is_empty() && parsed.trailing.is_empty());
    let again = write_file(
        parsed.header.signature,
        parsed.header.version,
        &parsed
            .blocks
            .iter()
            .map(|b| (b.kind, b.payload))
            .collect::<Vec<_>>(),
    );
    assert_eq!(again, file);
}

#[test]
fn rejects_block_running_past_file_size() {
    let mut file = write_file(
        Signature(*b"SDAT"),
        0x0100,
        &[(Signature(*b"INFO"), &[0; 8])],
    );
    file[20..24].copy_from_slice(&64u32.to_le_bytes());
    assert!(matches!(
        NitroFile::parse(&file),
        Err(NitroError::BlockSize { index: 0, .. })
    ));
}

use nds_nitro::{
    read_header, write_offset_table_file, BlockLayout, BlockSizes, ParseOptions,
    BYTE_ORDER_MARK_SWAPPED,
};

fn offset_table_file() -> Vec<u8> {
    // 16-byte header, 2 offsets, a 4-byte gap, block A (12 bytes), block B (8 bytes), slack.
    let header = read_header(&write_file(Signature(*b"BMD0"), 2, &[])).unwrap();
    let a = [b"MDL0".as_slice(), &12u32.to_le_bytes(), &[1, 2, 3, 4]].concat();
    let b = [b"TEX0".as_slice(), &8u32.to_le_bytes()].concat();
    write_offset_table_file(header, &[(&[0xAA; 4], &a), (&[], &b)], &[0xEE, 0xEE])
}

#[test]
fn offset_table_layout_round_trips() {
    let file = offset_table_file();
    // The sequential walk reads the offset table as a block header.
    assert!(NitroFile::parse(&file).is_err());
    let f = NitroFile::parse_with(&file, &ParseOptions::offset_table()).unwrap();
    assert_eq!(f.layout, BlockLayout::OffsetTable);
    assert_eq!(f.blocks.len(), 2);
    assert_eq!(f.blocks_start(), 24);
    assert_eq!(f.gap_before(0), &[0xAA; 4]);
    assert!(f.gap_before(1).is_empty());
    assert_eq!(f.blocks[0].offset, 28);
    assert_eq!(f.blocks[0].payload, &[1, 2, 3, 4]);
    assert_eq!(f.block(b"TEX0").unwrap().offset, 40);
    assert_eq!(f.slack(), &[0xEE, 0xEE]);
    let blocks: Vec<_> = (0..2)
        .map(|i| (f.gap_before(i), f.blocks[i].bytes(&f)))
        .collect();
    assert_eq!(write_offset_table_file(f.header, &blocks, f.slack()), file);
}

#[test]
fn offset_table_rejects_backward_offsets() {
    let mut file = offset_table_file();
    file[20..24].copy_from_slice(&28u32.to_le_bytes()); // block 1 overlaps block 0
    assert!(matches!(
        NitroFile::parse_with(&file, &ParseOptions::offset_table()),
        Err(NitroError::BlockOffset { index: 1, .. })
    ));
}

/// Sizes leaving out the 8-byte block headers, as one title's early G2D files store them.
fn header_exclusive_file() -> Vec<u8> {
    let mut f = write_file(
        Signature(*b"RECN"),
        0x0100,
        &[
            (Signature(*b"KBEC"), &[7; 12]),
            (Signature(*b"TXEU"), &[1, 2, 3, 4]),
        ],
    );
    let len = f.len() as u32;
    f[8..12].copy_from_slice(&(len - 16).to_le_bytes());
    f[20..24].copy_from_slice(&12u32.to_le_bytes());
    f[40..44].copy_from_slice(&4u32.to_le_bytes());
    f
}

#[test]
fn lenient_block_sizes_are_opt_in() {
    let file = header_exclusive_file();
    assert!(NitroFile::parse(&file).is_err());
    let f =
        NitroFile::parse_with(&file, &ParseOptions::strict().with_lenient_block_sizes()).unwrap();
    assert_eq!(f.block_sizes, BlockSizes::ExcludeHeader);
    assert_eq!(f.bytes.len(), file.len());
    assert_eq!(f.blocks[0].payload, &[7; 12]);
    assert_eq!(f.blocks[1].payload, &[1, 2, 3, 4]);
    assert!(f.slack().is_empty() && f.trailing.is_empty());
    assert_eq!(BlockSizes::ExcludeHeader.stored_size(4), 4);
    assert_eq!(
        BlockSizes::ExcludeHeader.stored_file_size(file.len(), 2),
        f.header.file_size as usize
    );
    // A well-formed file still parses the documented way under the lenient option.
    let ok = write_file(
        Signature(*b"RECN"),
        0x0100,
        &[(Signature(*b"KBEC"), &[0; 4])],
    );
    let g = NitroFile::parse_with(&ok, &ParseOptions::strict().with_lenient_block_sizes()).unwrap();
    assert_eq!(g.block_sizes, BlockSizes::IncludeHeader);
}

#[test]
fn swapped_byte_order_mark_is_opt_in_and_reported() {
    let mut file = write_file(
        Signature(*b"NARC"),
        0x0100,
        &[(Signature(*b"BTAF"), &[0; 4])],
    );
    file[4..6].copy_from_slice(&[0xFE, 0xFF]);
    assert!(matches!(
        NitroFile::parse(&file),
        Err(NitroError::ByteOrder(BYTE_ORDER_MARK_SWAPPED))
    ));
    let f =
        NitroFile::parse_with(&file, &ParseOptions::strict().with_swapped_byte_order()).unwrap();
    assert!(f.byte_order_swapped());
    assert_eq!(f.header.byte_order, BYTE_ORDER_MARK_SWAPPED);
    let g = NitroFile::parse_allowing(&file, &[BYTE_ORDER_MARK_SWAPPED]).unwrap();
    assert!(g.byte_order_swapped());
    assert!(
        !NitroFile::parse(&write_file(Signature(*b"NARC"), 0x0100, &[]))
            .unwrap()
            .byte_order_swapped()
    );
}
