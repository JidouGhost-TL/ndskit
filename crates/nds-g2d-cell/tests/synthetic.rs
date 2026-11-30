//! Synthetic fixtures: authored models through `relayout`, write, parse, compare; plus
//! truncation and invalid-field rejection.

use nds_g2d_cell::*;

fn oam(attr0: u16, attr1: u16, attr2: u16) -> OamAttr {
    OamAttr {
        attr0,
        attr1,
        attr2,
    }
}

fn sample_ncer() -> Ncer {
    let cells = vec![
        Cell {
            cell_attr: 0x0800 | 4,
            oam_offset: 0,
            oams: vec![oam(0x00F0, 0x41F0, 0x0000), oam(0x0000, 0x0000, 0x1004)],
            bounds: Some(BoundingRect {
                max_x: 8,
                max_y: 8,
                min_x: -16,
                min_y: -16,
            }),
        },
        Cell {
            cell_attr: 0x0800 | 2,
            oam_offset: 0,
            oams: vec![oam(0x40F8, 0x01F8, 0x0008)],
            bounds: Some(BoundingRect {
                max_x: 8,
                max_y: 0,
                min_x: -8,
                min_y: -8,
            }),
        },
    ];
    let mut bank = CellBank {
        cell_bank_attr: 1,
        cells_offset: 0,
        mapping: MappingMode::OneD32,
        cells,
        vram_transfer: Some(VramTransfer {
            offset: 0,
            max_bytes: 0x100,
            array_offset: 0,
            cells: vec![
                VramTransferCell {
                    src_offset: 0,
                    size: 0x100,
                },
                VramTransferCell {
                    src_offset: 0x100,
                    size: 0x40,
                },
            ],
            last_size_cut: false,
        }),
        string_bank: 0,
        extended: Some((
            0,
            UserExBlock::CellAttr {
                block_size: 0,
                bank: CellAttrBank {
                    num_attribute: 1,
                    array_offset: 0,
                    cells: vec![(0, vec![7]), (0, vec![9])],
                },
            },
        )),
        gaps: vec![],
        size: 0,
    };
    bank.relayout();
    G2dFile::new(
        *b"NCER",
        bank,
        Some(LabelBlock::Names {
            names: vec![b"Cell0".to_vec(), b"Cell1".to_vec()],
            tail: vec![],
        }),
    )
}

#[test]
fn ncer_authored_round_trip() {
    let f = sample_ncer();
    let bytes = f.to_bytes().unwrap();
    assert_eq!(&bytes[0..4], b"RECN");
    let g = parse_ncer(&bytes).unwrap();
    assert_eq!(g, f);
    assert_eq!(g.to_bytes().unwrap(), bytes);
    assert_eq!(g.labels().unwrap().name(1).as_deref(), Some("Cell1"));
    let c = &g.bank.cells[0];
    assert!(c.has_bounding_rect());
    assert_eq!(c.bounding_radius(), 16);
    assert_eq!(c.oams[0].y(), -16);
    assert_eq!(c.oams[0].x(), -16);
    assert_eq!(c.oams[0].dimensions(), Some((16, 16)));
    assert_eq!(c.oams[1].palette(), 1);
    assert_eq!(g.bank.cells[1].oams[0].dimensions(), Some((16, 8)));
    // Packed order: 24-byte header, two 16-byte cells, 18 bytes of OAMs padded to 20.
    assert_eq!(g.bank.vram_transfer.as_ref().unwrap().offset, 24 + 32 + 20);
    let j = json::ncer_json(&g);
    assert_eq!(j["bank"]["cells"][0]["oams"][1]["char_name"], 4);
    assert_eq!(j["bank"]["extended"]["values"][1][0], 9);
}

fn sample_nanr() -> Nanr {
    let f = |c: FrameContent| AnimFrame {
        content_offset: 0,
        frames: 4,
        pad16: 0xBEEF,
        content: c,
    };
    let mut bank = AnimBank {
        num_total_frames: 0,
        sequences_offset: 0,
        frames_offset: 0,
        contents_offset: 0,
        string_bank: 0,
        extended: Some((
            0,
            UserExBlock::AnimAttr {
                block_size: 0,
                bank: AnimAttrBank {
                    num_attribute: 1,
                    array_offset: 0,
                    sequences: vec![
                        AnimSequenceAttr {
                            pad16: 0xBEEF,
                            attr_offset: 0,
                            values: vec![1],
                            frames_offset: 0,
                            frames: vec![
                                AnimFrameAttr {
                                    offset: 0,
                                    values: vec![2],
                                },
                                AnimFrameAttr {
                                    offset: 0,
                                    values: vec![3],
                                },
                                AnimFrameAttr {
                                    offset: 0,
                                    values: vec![4],
                                },
                            ],
                        },
                        AnimSequenceAttr {
                            pad16: 0xBEEF,
                            attr_offset: 0,
                            values: vec![5],
                            frames_offset: 0,
                            frames: vec![AnimFrameAttr {
                                offset: 0,
                                values: vec![6],
                            }],
                        },
                    ],
                },
            },
        )),
        sequences: vec![
            AnimSequence {
                loop_start: 0,
                anim_type: AnimType::Cell,
                element: AnimElement::Index,
                play_mode: PlayMode::ForwardLoop,
                frames_offset: 0,
                frames: vec![
                    f(FrameContent::Index(0)),
                    f(FrameContent::Index(1)),
                    f(FrameContent::Index(0)),
                ],
            },
            AnimSequence {
                loop_start: 0,
                anim_type: AnimType::Cell,
                element: AnimElement::IndexSrt,
                play_mode: PlayMode::Reverse,
                frames_offset: 0,
                frames: vec![f(FrameContent::Srt(Srt {
                    index: 1,
                    rot_z: 0x4000,
                    sx: 0x2000,
                    sy: 0x1000,
                    px: -3,
                    py: 5,
                }))],
            },
        ],
        gaps: vec![],
        size: 0,
    };
    bank.relayout();
    G2dFile::new(*b"NANR", bank, None)
}

#[test]
fn nanr_authored_round_trip() {
    let f = sample_nanr();
    // Shared content: frame 2 reuses frame 0's index record.
    let s0 = &f.bank.sequences[0];
    assert_eq!(s0.frames[2].content_offset, s0.frames[0].content_offset);
    assert_eq!(f.bank.num_total_frames, 4);
    let bytes = f.to_bytes().unwrap();
    let g = parse_nanr(&bytes).unwrap();
    assert_eq!(g, f);
    assert_eq!(g.bank.sequences[0].total_video_frames(), 12);
    assert!(parse_nmar(&bytes).is_err(), "signature must match");
    let j = json::nanr_json(&g);
    assert_eq!(j["bank"]["sequences"][1]["frames"][0]["content"]["sx"], 2.0);
    assert_eq!(j["bank"]["sequences"][1]["play_mode"], "reverse");
}

#[test]
fn nmcr_authored_round_trip() {
    let mut bank = MultiCellBank {
        pad16: 0xBEEF,
        multicells_offset: 0,
        nodes_offset: 0,
        string_bank: 0,
        extended: None,
        multicells: vec![
            MultiCell {
                num_cell_anim: 2,
                nodes_offset: 0,
                nodes: vec![
                    MultiCellNode {
                        anim_sequence_idx: 3,
                        x: -20,
                        y: 4,
                        node_attr: 0x0021,
                    },
                    MultiCellNode {
                        anim_sequence_idx: 1,
                        x: 7,
                        y: -2,
                        node_attr: 0x0122,
                    },
                ],
            },
            MultiCell {
                num_cell_anim: 1,
                nodes_offset: 0,
                nodes: vec![MultiCellNode {
                    anim_sequence_idx: 0,
                    x: 0,
                    y: 0,
                    node_attr: 0x0020,
                }],
            },
        ],
        gaps: vec![],
        size: 0,
    };
    bank.relayout();
    let f = G2dFile::new(*b"NMCR", bank, None);
    let bytes = f.to_bytes().unwrap();
    let g = parse_nmcr(&bytes).unwrap();
    assert_eq!(g, f);
    let n = g.bank.multicells[0].nodes[1];
    assert_eq!(n.play_mode(), McPlayMode::Pause);
    assert!(n.visible());
    assert_eq!(n.cell_anim_idx(), 1);
}

/// The BuildNENR manual's example definition:
/// `< C, ent1, 0, 1, 3, 4 >`, `< C, ent2, 2 >`, `< C, ent3, 5, 6, 7, 8 >`,
/// `< M, ent4, 5, 6, 7, 8 >`.
#[test]
fn nenr_manual_example_round_trip() {
    let e = |t, s: &[u16]| Entity {
        pad16: 0xBEEF,
        sequences_offset: 0,
        sequences: s.to_vec(),
        entity_type: t,
    };
    let mut bank = EntityBank {
        pad16: 0xBEEF,
        entities_offset: 0,
        sequences_offset: 0,
        string_bank: 0,
        extended: None,
        entities: vec![
            e(EntityType::Cell, &[0, 1, 3, 4]),
            e(EntityType::Cell, &[2]),
            e(EntityType::Cell, &[5, 6, 7, 8]),
            e(EntityType::MultiCell, &[5, 6, 7, 8]),
        ],
        gaps: vec![],
        size: 0,
    };
    bank.relayout();
    assert_eq!(bank.entities[2].sequences_offset, 10);
    // 20-byte header, 4 × 12-byte entities, 13 × 2 sequence numbers, padded to 4.
    assert_eq!(bank.size, 20 + 48 + 28);
    let f = G2dFile::new(
        *b"NENR",
        bank,
        Some(LabelBlock::Names {
            names: vec![
                b"ent1".to_vec(),
                b"ent2".to_vec(),
                b"ent3".to_vec(),
                b"ent4".to_vec(),
            ],
            tail: vec![],
        }),
    );
    let bytes = f.to_bytes().unwrap();
    assert_eq!(&bytes[0..4], b"RNEN");
    let g = parse_nenr(&bytes).unwrap();
    assert_eq!(g, f);
    let j = json::nenr_json(&g);
    assert_eq!(j["bank"]["entities"][3]["type"], "multicell");
    assert_eq!(j["labels"][3], "ent4");
}

#[test]
fn every_truncation_is_an_error() {
    for bytes in [
        sample_ncer().to_bytes().unwrap(),
        sample_nanr().to_bytes().unwrap(),
    ] {
        let sig = [bytes[3], bytes[2], bytes[1], bytes[0]];
        for n in 0..bytes.len() {
            let r = match &sig {
                b"NCER" => parse_ncer(&bytes[..n]).map(|_| ()),
                _ => parse_nanr(&bytes[..n]).map(|_| ()),
            };
            assert!(r.is_err(), "prefix {n} of {:?} parsed", sig);
        }
    }
}

#[test]
fn trailing_bytes_round_trip() {
    let mut bytes = sample_ncer().to_bytes().unwrap();
    bytes.extend_from_slice(&[0xAA, 0xBB, 0xCC]);
    let f = parse_ncer(&bytes).unwrap();
    assert_eq!(f.trailing, vec![0xAA, 0xBB, 0xCC]);
    assert_eq!(f.to_bytes().unwrap(), bytes);
}

#[test]
fn invalid_fields_rejected() {
    // playMode 0 (NNS_G2D_ANIMATIONPLAYMODE_INVALID).
    let bytes = sample_nanr().to_bytes().unwrap();
    let seq = 16 + 8 + 24; // first sequence record
    let mut b = bytes.clone();
    b[seq + 8..seq + 12].copy_from_slice(&0u32.to_le_bytes());
    assert!(matches!(
        parse_nanr(&b),
        Err(Error::Invalid {
            what: "playMode",
            ..
        })
    ));
    // Unknown animation element.
    let mut b = bytes.clone();
    b[seq + 4..seq + 8].copy_from_slice(&0x0001_0007u32.to_le_bytes());
    assert!(parse_nanr(&b).is_err());
    // OAM shape 3.
    let mut b = sample_ncer().to_bytes().unwrap();
    let oam0 = 16 + 8 + 24 + 32;
    b[oam0 + 1] |= 0xC0;
    assert!(matches!(
        parse_ncer(&b),
        Err(Error::Invalid {
            what: "OAM shape",
            ..
        })
    ));
    // Pointer past the block.
    let mut b = sample_ncer().to_bytes().unwrap();
    b[16 + 8 + 4..16 + 8 + 8].copy_from_slice(&0xFFFF_FF00u32.to_le_bytes());
    assert!(parse_ncer(&b).is_err());
}

#[test]
fn labels_that_do_not_pack_stay_raw() {
    let l = LabelBlock::parse(&[1, 0, 0, 0, b'a', 0, 0, 0]);
    assert!(matches!(l, LabelBlock::Raw(_)));
    assert_eq!(l.to_bytes(), vec![1, 0, 0, 0, b'a', 0, 0, 0]);
    let l = LabelBlock::parse(&[0, 0, 0, 0, 4, 0, 0, 0, b'a', b'b', b'c', 0, b'd', 0, 0, 0]);
    assert_eq!(
        l,
        LabelBlock::Names {
            names: vec![b"abc".to_vec(), b"d".to_vec()],
            tail: vec![0, 0]
        }
    );
}

#[test]
fn header_exclusive_block_sizes_are_opt_in() {
    let mut f = sample_ncer();
    f.bank.cell_bank_attr |= 0x12; // undefined bits, as the early converter leaves them
    f.block_sizes = BlockSizes::ExcludeHeader;
    let bytes = f.to_bytes().unwrap();
    // fileSize and every block size leave out the 8-byte block headers.
    let declared = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    assert_eq!(declared + 8 * f.blocks.len(), bytes.len());
    assert!(parse_ncer(&bytes).is_err());
    let lenient = ParseOptions::strict().with_lenient_block_sizes();
    let g = parse_ncer_with(&bytes, &lenient).unwrap();
    assert_eq!(g, f);
    assert_eq!(g.to_bytes().unwrap(), bytes);
    // Documented files parse the same way with or without the option.
    let doc = sample_ncer().to_bytes().unwrap();
    assert_eq!(
        parse_ncer_with(&doc, &lenient).unwrap().block_sizes,
        BlockSizes::IncludeHeader
    );
}

#[test]
fn unset_sizes_are_lenient_only_and_exact() {
    let mut f = sample_nanr();
    f.blocks
        .retain(|b| matches!(b, nds_g2d_cell::FileBlock::Bank));
    f.block_sizes = BlockSizes::Unset;
    let bytes = f.to_bytes().unwrap();
    // fileSize is just the header, the block size 0.
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 16);
    assert_eq!(u32::from_le_bytes(bytes[20..24].try_into().unwrap()), 0);
    assert!(parse_nanr(&bytes).is_err());
    let g = parse_nanr_with(&bytes, &nds_g2d_cell::lenient_options()).unwrap();
    assert_eq!(g, f);
    assert_eq!(g.to_bytes().unwrap(), bytes);
}

#[test]
fn early_version_and_header_exclusive_file_size_are_lenient_only() {
    let mut f = sample_ncer();
    f.version = nds_g2d_cell::EARLY_VERSION;
    let bytes = f.to_bytes().unwrap();
    assert!(parse_ncer(&bytes).is_err());
    let g = parse_ncer_with(&bytes, &nds_g2d_cell::lenient_options()).unwrap();
    assert_eq!(g.to_bytes().unwrap(), bytes);
    // Other versions stay rejected, even leniently.
    let mut v2 = bytes.clone();
    v2[6..8].copy_from_slice(&0x0002u16.to_le_bytes());
    assert!(parse_ncer_with(&v2, &nds_g2d_cell::lenient_options()).is_err());

    let mut f = sample_ncer();
    f.block_sizes = BlockSizes::FileSizeExcludesHeaders;
    let bytes = f.to_bytes().unwrap();
    let declared = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    assert_eq!(declared + 8 * f.blocks.len(), bytes.len());
    assert!(parse_ncer(&bytes).is_err());
    let g = parse_ncer_with(&bytes, &nds_g2d_cell::lenient_options()).unwrap();
    assert_eq!(g.block_sizes, BlockSizes::FileSizeExcludesHeaders);
    assert_eq!(g.to_bytes().unwrap(), bytes);
}

#[test]
fn swapped_byte_order_mark_is_lenient_only() {
    let mut f = sample_ncer();
    f.byte_order = nds_nitro::BYTE_ORDER_MARK_SWAPPED;
    let bytes = f.to_bytes().unwrap();
    assert!(parse_ncer(&bytes).is_err());
    let g = parse_ncer_with(&bytes, &nds_g2d_cell::lenient_options()).unwrap();
    assert_eq!(g.to_bytes().unwrap(), bytes);
}

#[test]
fn cell_radius_carry_bit_is_lenient_only() {
    let mut f = sample_ncer();
    f.bank.cells[0].cell_attr |= 0x0040;
    let bytes = f.to_bytes().unwrap();
    assert!(parse_ncer(&bytes).is_err());
    let g = parse_ncer_with(&bytes, &nds_g2d_cell::lenient_options()).unwrap();
    assert_eq!(g.bank.cells[0].cell_attr & 0x0040, 0x0040);
    assert_eq!(g.to_bytes().unwrap(), bytes);
    // Bit 7 stays reserved.
    let mut f = sample_ncer();
    f.bank.cells[0].cell_attr |= 0x0080;
    let bytes = f.to_bytes().unwrap();
    assert!(parse_ncer_with(&bytes, &nds_g2d_cell::lenient_options()).is_err());
}
