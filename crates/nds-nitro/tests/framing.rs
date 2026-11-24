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
