use nds_nitro::{
    looks_like_nitro, write_file, NitroError, NitroFile, Signature, BYTE_ORDER_MARK_ZERO,
};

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
        BlockSizes::ExcludeHeader.stored_file_size(16, file.len(), 2),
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

#[test]
fn zero_byte_order_mark_is_opt_in_and_reported() {
    let mut file = write_file(
        Signature(*b"RPCN"),
        0x0100,
        &[(Signature(*b"TTLP"), &[0; 4])],
    );
    file[4..6].copy_from_slice(&[0, 0]);
    assert!(matches!(
        NitroFile::parse(&file),
        Err(NitroError::ByteOrder(BYTE_ORDER_MARK_ZERO))
    ));
    let opts = ParseOptions::strict().with_zero_byte_order();
    assert!(!opts.is_strict());
    let f = NitroFile::parse_with(&file, &opts).unwrap();
    assert!(f.byte_order_zero() && !f.byte_order_swapped());
    assert_eq!(f.blocks.len(), 1);
    // The swapped mark is still refused unless asked for too.
    file[4..6].copy_from_slice(&[0xFE, 0xFF]);
    assert!(NitroFile::parse_with(&file, &opts).is_err());
    assert!(NitroFile::parse_with(&file, &opts.with_swapped_byte_order()).is_ok());
}

#[test]
fn missing_trailing_blocks_are_opt_in_and_exact() {
    let mut file = write_file(
        Signature(*b"RGCN"),
        0x0101,
        &[(Signature(*b"RAHC"), &[0; 8])],
    );
    file[14..16].copy_from_slice(&2u16.to_le_bytes());
    assert!(matches!(
        NitroFile::parse(&file),
        Err(NitroError::Truncated { .. })
    ));
    let opts = ParseOptions::strict().with_missing_blocks();
    let f = NitroFile::parse_with(&file, &opts).unwrap();
    assert_eq!((f.blocks.len(), f.missing_blocks()), (1, 1));
    // Bytes left after the last block but too few for a header: still an error.
    let mut short = file.clone();
    short.extend_from_slice(&[0; 4]);
    let n = short.len() as u32;
    short[8..12].copy_from_slice(&n.to_le_bytes());
    assert!(NitroFile::parse_with(&short, &opts).is_err());
    // A file with no block at all is never accepted this way.
    let mut empty = write_file(Signature(*b"RGCN"), 0x0101, &[]);
    empty[14..16].copy_from_slice(&1u16.to_le_bytes());
    assert!(NitroFile::parse_with(&empty, &opts).is_err());
    // Complete files report nothing missing.
    let ok = write_file(
        Signature(*b"RGCN"),
        0x0101,
        &[(Signature(*b"RAHC"), &[0; 8])],
    );
    assert_eq!(
        NitroFile::parse_with(&ok, &opts).unwrap().missing_blocks(),
        0
    );
}

#[test]
fn file_size_excluding_block_headers_is_opt_in_and_exact() {
    let mut file = write_file(
        Signature(*b"RECN"),
        0x0001,
        &[(Signature(*b"KBEC"), &[5; 12])],
    );
    // Block size stays header-inclusive; fileSize leaves the block header out.
    let n = file.len() as u32 - 8;
    file[8..12].copy_from_slice(&n.to_le_bytes());
    assert!(NitroFile::parse(&file).is_err());
    let f =
        NitroFile::parse_with(&file, &ParseOptions::strict().with_lenient_block_sizes()).unwrap();
    assert_eq!(f.block_sizes, BlockSizes::FileSizeExcludesHeaders);
    assert_eq!(f.blocks[0].payload, &[5; 12]);
    assert!(f.slack().is_empty() && f.trailing.is_empty());
    assert_eq!(
        BlockSizes::FileSizeExcludesHeaders.stored_file_size(16, file.len(), 1),
        n as usize
    );
    assert_eq!(BlockSizes::FileSizeExcludesHeaders.stored_size(12), 20);
}

#[test]
fn unset_sizes_are_opt_in_and_single_block_only() {
    let mut file = write_file(
        Signature(*b"RNAN"),
        0x0100,
        &[(Signature(*b"KNBA"), &[3; 10])],
    );
    file[8..12].copy_from_slice(&16u32.to_le_bytes());
    file[20..24].copy_from_slice(&0u32.to_le_bytes());
    assert!(NitroFile::parse(&file).is_err());
    let opts = ParseOptions::strict().with_unset_sizes();
    let f = NitroFile::parse_with(&file, &opts).unwrap();
    assert_eq!(f.block_sizes, BlockSizes::Unset);
    assert_eq!(f.blocks.len(), 1);
    assert_eq!(f.blocks[0].payload, &[3; 10]);
    assert!(f.slack().is_empty() && f.trailing.is_empty());
    assert_eq!(BlockSizes::Unset.stored_size(10), 0);
    assert_eq!(BlockSizes::Unset.stored_file_size(16, file.len(), 1), 16);
    // A nonzero block size, or two declared blocks, is not this variant.
    let mut sized = file.clone();
    sized[20..24].copy_from_slice(&4u32.to_le_bytes());
    assert!(NitroFile::parse_with(&sized, &opts).is_err());
    let mut two = file.clone();
    two[14..16].copy_from_slice(&2u16.to_le_bytes());
    assert!(NitroFile::parse_with(&two, &opts).is_err());
    // Documented files are unaffected.
    let ok = write_file(
        Signature(*b"RNAN"),
        0x0100,
        &[(Signature(*b"KNBA"), &[3; 8])],
    );
    assert_eq!(
        NitroFile::parse_with(&ok, &opts).unwrap().block_sizes,
        BlockSizes::IncludeHeader
    );
}
