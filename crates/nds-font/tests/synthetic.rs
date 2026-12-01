//! Synthetic NFTR fixtures: structure, round-trip, lookups, pixels, exports, rendering
//! and rejection of malformed input.
use nds_font::{
    bdf, glyph_sheet, metrics_json, render_codes, render_text, split_codes, CharWidths, CodeMap,
    Encoding, Font, FontBlock, FontInfo, GlyphBlock, LooseFraming, MapMethod, RenderOptions,
    SheetOptions, WidthBlock, VERSION_0_1, VERSION_1_1, VERSION_1_2,
};

fn cw(left: i8, glyph_width: u8, char_width: i8) -> CharWidths {
    CharWidths {
        left,
        glyph_width,
        char_width,
    }
}

/// Four 4x3 1bpp glyphs: 0 blank, 1 full, 2 left column, 3 top row.
fn glyphs(bpp: u8) -> GlyphBlock {
    let mut g = GlyphBlock {
        cell_width: 4,
        cell_height: 3,
        cell_size: (4 * 3 * bpp as u16).div_ceil(8),
        baseline_pos: 2,
        max_char_width: 5,
        bpp,
        flags: 0,
        flags_reserved: false,
        width_prefix: false,
        data: vec![0; 4 * (4 * 3 * bpp as usize).div_ceil(8)],
        padding: vec![],
    };
    let max = ((1u16 << bpp) - 1) as u8;
    g.set_glyph_pixels(1, &[max; 12]).unwrap();
    let mut col = [0u8; 12];
    for y in 0..3 {
        col[y * 4] = max;
    }
    g.set_glyph_pixels(2, &col).unwrap();
    let mut row = [0u8; 12];
    row[..4].fill(1);
    g.set_glyph_pixels(3, &row).unwrap();
    let pad = (4 - (8 + g.data.len()) % 4) % 4;
    g.padding = vec![0; pad];
    g
}

/// FINF, CGLP, two width blocks and three maps whose list order differs from file order.
fn font(version: u16) -> Font {
    let info = FontInfo {
        font_type: 0,
        linefeed: 4,
        alter_char_index: 0,
        default_width: if version == VERSION_0_1 {
            cw(0, 4, 4)
        } else {
            cw(0, 4, 5)
        },
        encoding: 1,
        reserved_old: 0,
        glyph_link: Some(1),
        width_link: Some(3), // second width block in file order comes first in the list
        map_link: Some(4),
        extension: if version == VERSION_1_2 {
            vec![3, 5, 2, 0]
        } else {
            vec![]
        },
    };
    let old = version == VERSION_0_1;
    let w = |left: i8, gw: u8, adv: i8| {
        if old {
            cw(left, gw, left + gw as i8)
        } else {
            cw(left, gw, adv)
        }
    };
    let es = if old { 2 } else { 3 };
    let wpad = |n: usize| vec![0u8; (4 - (8 + n * es) % 4) % 4];
    let blocks = vec![
        FontBlock::Info(info),
        FontBlock::Glyphs(GlyphBlock {
            flags_reserved: version <= 0x0100,
            width_prefix: false,
            ..glyphs(1)
        }),
        FontBlock::Widths(WidthBlock {
            index_begin: 2,
            index_end: 3,
            next: None,
            widths: vec![w(1, 1, 3), w(0, 4, 4)],
            padding: wpad(2),
        }),
        FontBlock::Widths(WidthBlock {
            index_begin: 0,
            index_end: 1,
            next: Some(2),
            widths: vec![w(0, 0, 2), w(-1, 4, 3)],
            padding: wpad(2),
        }),
        FontBlock::Map(CodeMap {
            ccode_begin: 0x41,
            ccode_end: 0x42,
            reserved: 0,
            dangling_next: None,
            next: Some(6),
            method: MapMethod::Direct { offset: 1 },
            padding: vec![0, 0],
        }),
        FontBlock::Map(CodeMap {
            ccode_begin: 0x3000,
            ccode_end: 0x3002,
            reserved: 0,
            dangling_next: None,
            next: None,
            method: MapMethod::Scan {
                entries: vec![(0x3000, 3), (0x3002, 2)],
            },
            padding: vec![0, 0],
        }),
        FontBlock::Map(CodeMap {
            ccode_begin: 0x20,
            ccode_end: 0x42,
            reserved: 0,
            dangling_next: None,
            next: Some(5),
            method: MapMethod::Table {
                indices: {
                    let mut t = vec![0xFFFF; 0x23];
                    t[0] = 0;
                    t[0x22] = 3; // 'B' is shadowed by the direct map earlier in the list
                    t
                },
            },
            padding: vec![0, 0],
        }),
    ];
    Font {
        version,
        header_extension: vec![],
        blocks,
        slack: vec![],
        trailing: vec![],
        loose: None,
    }
}

#[test]
fn round_trips_every_version_and_list_order() {
    for v in [VERSION_0_1, 0x0100, VERSION_1_1, VERSION_1_2] {
        let f = font(v);
        let bytes = f.to_bytes().unwrap();
        let back = Font::parse(&bytes).unwrap();
        assert_eq!(back, f, "version {v:#06x}");
        assert_eq!(back.to_bytes().unwrap(), bytes);
        assert_eq!(bytes.len() % 4, 0);
    }
    // Block sizes: 0.1 width entries are 2 bytes, later 3.
    let b01 = font(VERSION_0_1).to_bytes().unwrap();
    let b11 = font(VERSION_1_1).to_bytes().unwrap();
    assert!(b01.len() < b11.len());
}

#[test]
fn lookups_follow_lists_defaults_and_alternate() {
    let f = font(VERSION_1_1);
    assert_eq!(f.code_maps().len(), 3);
    assert_eq!(f.code_maps()[0].method.name(), "direct");
    assert_eq!(f.find_glyph_index(0x41), Some(1));
    assert_eq!(f.find_glyph_index(0x42), Some(2)); // direct map wins over the table
    assert_eq!(f.find_glyph_index(0x20), Some(0));
    assert_eq!(f.find_glyph_index(0x21), None); // 0xFFFF in the table
    assert_eq!(f.find_glyph_index(0x3002), Some(2));
    assert_eq!(f.find_glyph_index(0x3001), None);
    assert_eq!(f.glyph_index(0x9999), 0); // alternate glyph
    assert_eq!(f.widths_of(1), cw(-1, 4, 3));
    assert_eq!(f.widths_of(3), cw(0, 4, 4));
    let mapping = f.mapping();
    assert_eq!(
        mapping,
        vec![(0x20, 0), (0x41, 1), (0x42, 2), (0x3000, 3), (0x3002, 2)]
    );
    assert!(f.lint().is_empty(), "{:?}", f.lint());
    assert_eq!(f.encoding(), Encoding::Utf16);
}

#[test]
fn missing_chars_follow_the_code_maps() {
    let f = font(VERSION_1_1); // UTF-16: ' ', 'A', 'B', U+3000, U+3002
    assert!(f.missing_chars("AB A\n").is_empty());
    assert_eq!(f.missing_chars("ABC!\u{3001}C"), vec!['C', '!', '\u{3001}']);
    assert_eq!(f.missing_chars("\u{1F600}"), vec!['\u{1F600}']); // outside 16 bits
    assert_eq!(f.code_for_char('\u{3002}'), Some(0x3002));
}

#[test]
fn pixels_round_trip_for_every_depth() {
    for bpp in 1..=8u8 {
        let mut g = glyphs(bpp);
        let max = ((1u16 << bpp) - 1) as u8;
        let vals: Vec<u8> = (0..12).map(|i| (i as u8 * 7) & max).collect();
        g.set_glyph_pixels(0, &vals).unwrap();
        assert_eq!(g.glyph_pixels(0).unwrap(), vals, "bpp {bpp}");
        assert_eq!(g.glyph_pixels(1).unwrap(), vec![max; 12]);
        if bpp < 8 {
            assert!(g.set_glyph_pixels(0, &[max + 1; 12]).is_err());
        }
    }
    // MSB-first stream: glyph 2 (left column) at 1bpp is 0b1000_1000, 0b1000_0000.
    let g = glyphs(1);
    assert_eq!(g.glyph_bytes(2).unwrap(), &[0x88, 0x80]);
}

#[test]
fn exports_and_render() {
    let f = font(VERSION_1_1);
    let sheet = glyph_sheet(&f, &SheetOptions::default()).unwrap();
    assert_eq!(sheet.width as usize, 4 * 5 + 1);
    let j = metrics_json(&f);
    assert_eq!(j["glyph_count"], 4);
    assert_eq!(j["mapping"][1]["char"], "A");
    let b = bdf(&f, "test");
    assert!(b.contains("CHARS 5") && b.contains("ENCODING 65"));
    // "AB": A advances 3 (left -1, glyph 4), B (glyph 2: left 1, width 1, advance 3).
    let opts = RenderOptions {
        margin: 0,
        h_space: 1,
        ..RenderOptions::default()
    };
    let img = render_text(&f, "AB", &opts).unwrap();
    // Pen span 3 + 1 + 3 = 7; A's ink starts at -1.
    assert_eq!((img.width, img.height), (8, 3));
    let two = render_codes(&f, &[0x41, 0x0A, 0x41], &opts).unwrap();
    assert_eq!(two.height, 4 + 3);
}

#[test]
fn encodings_split() {
    assert_eq!(
        split_codes(Encoding::ShiftJis, &[0x41, 0x82, 0xA0, 0x0A]).unwrap(),
        vec![0x41, 0x82A0, 0x0A]
    );
    assert_eq!(
        split_codes(Encoding::Utf16, &[0x42, 0x30, 0x41, 0x00]).unwrap(),
        vec![0x3042, 0x41]
    );
    assert_eq!(
        split_codes(Encoding::Utf8, "あA".as_bytes()).unwrap(),
        vec![0x3042, 0x41]
    );
    assert_eq!(nds_font::unicode_to_cp1252('€'), Some(0x80));
    assert_eq!(nds_font::cp1252_to_unicode(0x81), None);
    assert!(split_codes(Encoding::ShiftJis, &[0x82]).is_err());
}

fn corrupt(f: impl FnOnce(&mut Vec<u8>)) -> bool {
    let mut b = font(VERSION_1_1).to_bytes().unwrap();
    f(&mut b);
    Font::parse(&b).is_err()
}

#[test]
fn rejects_malformed_input() {
    // FINF body at 0x18; CGLP block at 0x2C (body 0x34).
    assert!(corrupt(|b| b[0] = b'X')); // magic
    assert!(corrupt(|b| b[6] = 0x05)); // unknown version
    assert!(corrupt(|b| b.truncate(40))); // truncated
    assert!(corrupt(|b| b[0x18] = 1)); // fontType
    assert!(corrupt(|b| b[0x18 + 7] = 9)); // encoding
    assert!(corrupt(|b| b[0x18 + 8] += 4)); // pGlyph not at a CGLP body
    assert!(corrupt(|b| b[0x34 + 2] = 3)); // cellSize mismatch
    assert!(corrupt(|b| b[0x34 + 6] = 9)); // bpp
                                           // A cycle in the width list: point the second list block back at the first.
    let f = font(VERSION_1_1);
    let bytes = f.to_bytes().unwrap();
    let parsed = Font::parse(&bytes).unwrap();
    let mut cyc = parsed.clone();
    if let FontBlock::Widths(w) = &mut cyc.blocks[2] {
        w.next = Some(3);
    }
    assert!(Font::parse(&cyc.to_bytes().unwrap()).is_err());
    // Non-zero padding.
    let mut pad = parsed.clone();
    if let FontBlock::Map(m) = &mut pad.blocks[4] {
        m.padding = vec![0, 1];
    }
    assert!(Font::parse(&pad.to_bytes().unwrap()).is_err());
    // Missing glyph block.
    let mut none = parsed;
    none.blocks.remove(1);
    if let FontBlock::Info(i) = &mut none.blocks[0] {
        i.glyph_link = None;
        i.width_link = Some(2);
        i.map_link = Some(3);
    }
    for b in none.blocks.iter_mut() {
        match b {
            FontBlock::Widths(w) => w.next = w.next.map(|n| n - 1),
            FontBlock::Map(m) => m.next = m.next.map(|n| n - 1),
            _ => {}
        }
    }
    assert!(Font::parse(&none.to_bytes().unwrap()).is_err());
}

/// The runtime variant: width-prefixed cells, a raw table under `CWDH`, a `fileSize`
/// short of the blocks and a block size without its alignment padding.
fn prefixed_font(loose: Option<LooseFraming>) -> Font {
    let info = FontInfo {
        font_type: 0,
        linefeed: 4,
        alter_char_index: 0,
        default_width: cw(0, 4, 5),
        encoding: 1,
        reserved_old: 0,
        glyph_link: Some(1),
        width_link: Some(2),
        map_link: Some(3),
        extension: vec![],
    };
    // Three 4x3 1bpp cells of 3 width bytes + 2 image bytes: 8 + 15 = 23, padded to 24.
    let mut g = GlyphBlock {
        cell_size: 5,
        width_prefix: true,
        data: vec![0; 15],
        padding: vec![0],
        ..glyphs(1)
    };
    for (i, w) in [[0u8, 0, 2], [0xFF, 4, 3], [1, 1, 3]].iter().enumerate() {
        g.data[i * 5..i * 5 + 3].copy_from_slice(w);
    }
    g.set_glyph_pixels(1, &[1; 12]).unwrap();
    Font {
        version: VERSION_1_1,
        header_extension: vec![],
        blocks: vec![
            FontBlock::Info(info),
            FontBlock::Glyphs(g),
            FontBlock::Other {
                kind: *b"HDWC",
                payload: vec![8, 7, 12, 0, 16, 0, 0, 0, 0xAA, 0x55, 0, 0],
            },
            // The last map spans every code and links past the file end.
            FontBlock::Map(CodeMap {
                ccode_begin: 0,
                ccode_end: 0xFFFF,
                reserved: 0,
                next: None,
                dangling_next: Some(0xFFFF_FFF0),
                method: MapMethod::Scan {
                    entries: vec![(0x41, 0), (0x42, 1), (0x43, 2)],
                },
                padding: vec![0, 0],
            }),
        ],
        slack: vec![],
        trailing: vec![],
        loose,
    }
}

#[test]
fn width_prefixed_cells_with_loose_framing() {
    let f = prefixed_font(Some(LooseFraming {
        declared_file_size: 0x40,
        size_shortfall: vec![0, 1, 0, 0],
    }));
    let bytes = f.to_bytes().unwrap();
    assert_eq!(u32::from_le_bytes(bytes[8..12].try_into().unwrap()), 0x40);
    // CGLP at 0x2C stores 31 (no padding byte); CWDH still starts at 0x2C + 32.
    assert_eq!(
        u32::from_le_bytes(bytes[0x30..0x34].try_into().unwrap()),
        31
    );
    assert_eq!(&bytes[0x4C..0x50], b"HDWC");
    let back = Font::parse(&bytes).unwrap();
    assert_eq!(back, f);
    assert_eq!(back.to_bytes().unwrap(), bytes);
    let g = back.glyphs();
    assert_eq!(g.glyph_count(), 3);
    assert_eq!(g.glyph_pixels(1).unwrap(), vec![1; 12]);
    assert_eq!(g.glyph_pixels(0).unwrap(), vec![0; 12]);
    assert_eq!(back.widths_of(1), cw(-1, 4, 3));
    assert_eq!(back.own_widths(2), Some(cw(1, 1, 3)));
    assert!(back.width_blocks().is_empty());
    assert_eq!(back.find_glyph_index(0x42), Some(1));
    assert!(metrics_json(&back)["cell"]["width_prefix"] == true);
    assert!(glyph_sheet(&back, &SheetOptions::default()).is_ok());
    assert!(render_text(&back, "ABC", &RenderOptions::default()).is_ok());

    // The variant is only read together with the loose framing it was found with: the
    // same cells under documented framing are rejected (cellSize mismatch).
    let documented = prefixed_font(None).to_bytes().unwrap();
    assert!(Font::parse(&documented).is_err());
    // A link that addresses no block is kept only on a map spanning every code.
    let mut narrow = f.clone();
    if let FontBlock::Map(m) = &mut narrow.blocks[3] {
        m.ccode_begin = 0x41;
    }
    assert!(Font::parse(&narrow.to_bytes().unwrap()).is_err());
    // Blocks that do not end at the buffer end are not loose framing.
    let mut short = bytes.clone();
    short.push(0);
    assert!(Font::parse(&short).is_err());
}
