use nds_g2d::*;

fn grad_colors(n: usize) -> Vec<u16> {
    (0..n)
        .map(|i| (i as u16).wrapping_mul(0x0421) & 0x7FFF)
        .collect()
}

#[test]
fn palette_round_trip_and_expand() {
    let p = PaletteData::new(TexFmt::Pltt16, false, grad_colors(32));
    let file = PaletteFile::new(p, Some(PaletteCompressInfo::new(vec![3, 7])));
    let bytes = file.to_bytes();
    assert_eq!(&bytes[0..4], b"RLCN");
    let back = PaletteFile::parse(&bytes).unwrap();
    assert_eq!(back, file);
    assert_eq!(back.to_bytes(), bytes);
    let ex = back.expanded_colors();
    assert_eq!(ex.len(), 8 * 16);
    assert_eq!(&ex[48..64], back.palette().palette(0));
    assert_eq!(&ex[112..128], back.palette().palette(1));
    assert!(ex[..48].iter().all(|&c| c == 0));
}

#[test]
fn palette_keeps_user_blocks_and_slack() {
    let p = PaletteData::new(TexFmt::Pltt256, true, grad_colors(256));
    let mut file = PaletteFile::new(p, None);
    file.blocks.push(PaletteBlock::Other(RawBlock {
        kind: nds_nitro::Signature(*b"TXEU"),
        payload: vec![1, 2, 3, 4, 5],
    }));
    file.frame.slack = vec![0, 0, 0];
    file.frame.trailing = vec![0xFF; 4];
    let bytes = file.to_bytes();
    let back = PaletteFile::parse(&bytes).unwrap();
    assert_eq!(back.to_bytes(), bytes);
    assert!(back.palette().is_extended());
    assert!(back.other_blocks().next().unwrap().is_user_extension());
}

#[test]
fn short_palette_block_absorbs_slack() {
    let p = PaletteData::new(TexFmt::Pltt16, false, grad_colors(16));
    let mut bytes = PaletteFile::new(p, None).to_bytes();
    // Write the block size without its header, as some converters do.
    let size = u32::from_le_bytes(bytes[20..24].try_into().unwrap());
    bytes[20..24].copy_from_slice(&(size - 8).to_le_bytes());
    let back = PaletteFile::parse(&bytes).unwrap();
    assert_eq!(back.palette().colors.len(), 16);
    assert!(back.frame.slack.is_empty());
    assert_eq!(back.to_bytes(), bytes);
}

#[test]
fn character_2d_and_1d() {
    // 2x1 characters, 4bpp: char 0 = all index 1, char 1 = column index.
    let mut data = vec![0x11u8; 32];
    for _ in 0..8 {
        data.extend_from_slice(&[0x10, 0x32, 0x54, 0x76]);
    }
    let c = CharacterData::new_2d(2, 1, Bpp::Four, CharacterLayout::Character, data.clone());
    let file = CharacterFile::new(
        c,
        Some(CharacterPos {
            src_x: 0,
            src_y: 2,
            src_w: 2,
            src_h: 1,
        }),
    );
    let bytes = file.to_bytes();
    let back = CharacterFile::parse(&bytes).unwrap();
    assert_eq!(back.to_bytes(), bytes);
    assert_eq!(back.position().unwrap().src_y, 2);
    let ch = back.characters();
    assert_eq!(ch.size_in_chars(), Some((2, 1)));
    assert_eq!(ch.char_indices(0, None).unwrap(), [1; 64]);
    let c1 = ch.char_indices(1, None).unwrap();
    assert_eq!(&c1[..8], &[0, 1, 2, 3, 4, 5, 6, 7]);

    let one_d = CharacterData::new_1d(Bpp::Eight, Mapping::Char1d128k, vec![5; 128]);
    let bytes = CharacterFile::new(one_d, None).to_bytes();
    let back = CharacterFile::parse(&bytes).unwrap();
    assert_eq!(back.characters().size_in_chars(), None);
    assert_eq!(back.characters().char_count(), 2);
    assert_eq!(back.to_bytes(), bytes);
}

#[test]
fn bitmap_layout_cuts_characters_from_lines() {
    // 16x8 pixel 8bpp bitmap: pixel value = x.
    let mut data = Vec::new();
    for _ in 0..8 {
        data.extend(0u8..16);
    }
    let c = CharacterData::new_2d(2, 1, Bpp::Eight, CharacterLayout::Bitmap, data);
    assert_eq!(c.layout(), CharacterLayout::Bitmap);
    let right = c.char_indices(1, None).unwrap();
    assert_eq!(&right[..8], &[8, 9, 10, 11, 12, 13, 14, 15]);
    assert_eq!(&right[56..], &[8, 9, 10, 11, 12, 13, 14, 15]);
}

#[test]
fn rejects_bad_fields() {
    // A short sheet whose characters repeat is not a character-compressed set.
    let c = CharacterData::new_2d(4, 4, Bpp::Four, CharacterLayout::Character, vec![0; 64]);
    let bytes = CharacterFile::new(c, None).to_bytes();
    assert!(matches!(
        CharacterFile::parse(&bytes),
        Err(G2dError::Field { .. })
    ));
    let s = ScreenData::from_entries(
        16,
        8,
        ColorMode::Color16x16,
        ScreenFormat::Text,
        &[ScreenEntry::default(); 1],
    );
    let bytes = ScreenFile::new(s).to_bytes();
    assert!(ScreenFile::parse(&bytes).is_err());
    assert!(matches!(
        PaletteFile::parse(&bytes),
        Err(G2dError::Signature(_))
    ));
    for n in 0..bytes.len() {
        let _ = G2dFile::parse(&bytes[..n]);
    }
}

#[test]
fn screen_entries_and_compose() {
    let e = ScreenEntry {
        char_name: 0x3AB,
        h_flip: true,
        v_flip: false,
        palette: 9,
    };
    assert_eq!(ScreenEntry::from_u16(e.to_u16()), e);

    // Character 0: left column index 1, rest 2. Palette 1 maps 1 -> red, 2 -> blue.
    let mut px = [2u8; 64];
    for y in 0..8 {
        px[y * 8] = 1;
    }
    let mut data = vec![0u8; 32];
    formatkit_pixel::pack_4bpp_into(
        &px,
        formatkit_pixel::NibbleOrder::LowFirst,
        formatkit_pixel::IndexPolicy::Reject,
        &mut data,
    )
    .unwrap();
    let chars = CharacterData::new_2d(1, 1, Bpp::Four, CharacterLayout::Character, data);
    let mut colors = vec![0u16; 32];
    colors[17] = 0x001F;
    colors[18] = 0x7C00;
    let entries = [
        ScreenEntry {
            char_name: 0,
            h_flip: false,
            v_flip: false,
            palette: 1,
        },
        ScreenEntry {
            char_name: 0,
            h_flip: true,
            v_flip: false,
            palette: 1,
        },
        ScreenEntry {
            char_name: 5,
            ..Default::default()
        },
    ];
    let s = ScreenData::from_entries(24, 8, ColorMode::Color16x16, ScreenFormat::Text, &entries);
    let file = ScreenFile::new(s);
    let bytes = file.to_bytes();
    let back = ScreenFile::parse(&bytes).unwrap();
    assert_eq!(back.to_bytes(), bytes);
    let r = render_screen(
        back.screen(),
        Some(&chars),
        &colors,
        PaletteOptions::default(),
    )
    .unwrap();
    assert_eq!((r.image.width, r.image.height), (24, 8));
    assert_eq!(r.missing_chars, 1);
    let at = |x: usize| &r.image.rgba[x * 4..x * 4 + 4];
    assert_eq!(at(0), &[255, 0, 0, 255]);
    assert_eq!(at(1), &[0, 0, 255, 255]);
    assert_eq!(at(15), &[255, 0, 0, 255]);
    assert_eq!(at(8), &[0, 0, 255, 255]);
    assert_eq!(at(16), &[0, 0, 0, 0]);
    let png = to_png(&r.image).unwrap();
    assert_eq!(&png[1..4], b"PNG");
}

#[test]
fn swatch_and_sheet_sizes() {
    let img = palette_swatch(&grad_colors(256), 4).unwrap();
    assert_eq!((img.width, img.height), (64, 64));
    let one_d = CharacterData::new_1d(Bpp::Four, Mapping::Char1d32k, vec![0x21; 32 * 20]);
    let r = render_character_sheet(&one_d, &grad_colors(16), SheetOptions::default()).unwrap();
    assert_eq!((r.image.width, r.image.height), (128, 16));
}

#[test]
fn ncpr_signature_parses_like_nclr() {
    let mut file = PaletteFile::new(
        PaletteData::new(TexFmt::Pltt16, false, grad_colors(16)),
        None,
    );
    file.frame = Frame::new(*b"NCPR", 0x0100);
    let bytes = file.to_bytes();
    assert_eq!(&bytes[0..4], b"RPCN");
    let back = PaletteFile::parse(&bytes).unwrap();
    assert!(back.is_ncpr());
    assert_eq!(back.to_bytes(), bytes);
}

#[test]
fn short_character_block_absorbs_trailing() {
    let c = CharacterData::new_2d(1, 1, Bpp::Eight, CharacterLayout::Bitmap, vec![7; 64]);
    let mut bytes = CharacterFile::new(c, None).to_bytes();
    // Block size and file size both 8 short; the last 8 pixels sit after fileSize.
    let fs = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    bytes[8..12].copy_from_slice(&(fs - 8).to_le_bytes());
    let bs = u32::from_le_bytes(bytes[20..24].try_into().unwrap());
    bytes[20..24].copy_from_slice(&(bs - 8).to_le_bytes());
    let back = CharacterFile::parse(&bytes).unwrap();
    assert_eq!(back.characters().data.len(), 64);
    assert!(back.frame.overrun.is_some());
    assert_eq!(back.to_bytes(), bytes);
}

#[test]
fn affine_ext_and_bitmap_screens() {
    // Affine: 8-bit names.
    let s = ScreenData {
        width: 16,
        height: 8,
        color_mode: ColorMode::Color256x1,
        format: ScreenFormat::Affine,
        data: vec![1, 0],
        tail: vec![],
    };
    let bytes = ScreenFile::new(s).to_bytes();
    let back = ScreenFile::parse(&bytes).unwrap();
    assert_eq!(back.screen().entry(0, 0).unwrap().char_name, 1);
    assert_eq!(back.to_bytes(), bytes);
    // Affine extended with 256x16: palette selects a 256-color extended palette.
    let chars = CharacterData::new_2d(1, 1, Bpp::Eight, CharacterLayout::Character, vec![3; 64]);
    let mut colors = vec![0u16; 512];
    colors[256 + 3] = 0x03E0;
    let e = ScreenEntry {
        char_name: 0,
        h_flip: false,
        v_flip: true,
        palette: 1,
    };
    let s = ScreenData::from_entries(8, 8, ColorMode::Color256x16, ScreenFormat::AffineExt, &[e]);
    let r = render_screen(&s, Some(&chars), &colors, PaletteOptions::default()).unwrap();
    assert_eq!(&r.image.rgba[..4], &[0, 255, 0, 255]);
    // Direct-color bitmap: bit 15 is alpha.
    let s = ScreenData {
        width: 2,
        height: 1,
        color_mode: ColorMode::Color256x1,
        format: ScreenFormat::DirectBitmap,
        data: vec![0x1F, 0x80, 0x1F, 0x00],
        tail: vec![],
    };
    let bytes = ScreenFile::new(s).to_bytes();
    let back = ScreenFile::parse(&bytes).unwrap();
    let r = render_screen(back.screen(), None, &[], PaletteOptions::default()).unwrap();
    assert_eq!(&r.image.rgba, &[255, 0, 0, 255, 255, 0, 0, 0]);
}

#[test]
fn wide_text_screen_block_order() {
    // 64x1 characters stored as two 32x32 blocks would need 2048 entries; use 64x32.
    let mut entries = vec![ScreenEntry::default(); 64 * 32];
    // Block order: entry (33, 0) lives at index 1024 + 1.
    for (i, e) in entries.iter_mut().enumerate() {
        let (b, r) = (i / 1024, i % 1024);
        let (x, y) = (b * 32 + r % 32, r / 32);
        e.char_name = (y * 64 + x) as u16 & 0x3FF;
    }
    let s = ScreenData::from_entries(
        512,
        256,
        ColorMode::Color16x16,
        ScreenFormat::Text,
        &entries,
    );
    assert_eq!(s.entry_index(33, 0, ScreenLayout::Blocks), 1025);
    assert_eq!(s.entry_index(33, 0, ScreenLayout::Linear), 33);
    assert_eq!(s.layout(), ScreenLayout::Blocks);
    assert_eq!(
        s.entry_at(33, 1, ScreenLayout::Blocks).unwrap().char_name,
        64 + 33
    );
}

#[test]
fn character_compressed_set_is_accepted() {
    // 3 distinct characters stored for a 4x4 sheet: kept, rendered into the first cells.
    let data: Vec<u8> = (0..3u8).flat_map(|k| [k + 1; 32]).collect();
    let c = CharacterData::new_2d(4, 4, Bpp::Four, CharacterLayout::Character, data);
    assert!(c.is_compressed_set());
    let bytes = CharacterFile::new(c, None).to_bytes();
    let back = CharacterFile::parse(&bytes).unwrap();
    assert_eq!(back.to_bytes(), bytes);
    let ch = back.characters();
    assert_eq!(ch.char_count(), 3);
    let r = render_character_sheet(ch, &grad_colors(16), SheetOptions::default()).unwrap();
    assert_eq!(
        (r.image.width, r.image.height, r.missing_chars),
        (32, 32, 13)
    );
    // A partial last character is never a set.
    let c = CharacterData::new_2d(4, 4, Bpp::Four, CharacterLayout::Character, vec![1; 40]);
    assert!(!c.is_compressed_set());
    // A full sheet is not flagged.
    let full: Vec<u8> = (0..16u8).flat_map(|k| [k; 32]).collect();
    let c = CharacterData::new_2d(4, 4, Bpp::Four, CharacterLayout::Character, full);
    assert!(!c.is_compressed_set());
}

#[test]
fn translucent_bitmap_texels() {
    // A3I5 bitmap, 1x1 character: texel = alpha 7 / color 1, then alpha 0.
    let mut data = vec![0u8; 64];
    data[0] = 0xE1;
    let mut c = CharacterData::new_2d(1, 1, Bpp::Eight, CharacterLayout::Bitmap, data.clone());
    c.pixel_format = TexFmt::A3I5;
    let bytes = CharacterFile::new(c.clone(), None).to_bytes();
    let back = CharacterFile::parse(&bytes).unwrap();
    assert_eq!(back.to_bytes(), bytes);
    assert!(back.characters().is_translucent());
    let colors = [0u16, 0x001F];
    let r = render_character_sheet(back.characters(), &colors, SheetOptions::default()).unwrap();
    assert_eq!(&r.image.rgba[0..4], &[255, 0, 0, 255]);
    assert_eq!(r.image.rgba[7], 0);
    // Character layout keeps rejecting the texture formats.
    c.character_format = 0;
    let bytes = CharacterFile::new(c, None).to_bytes();
    assert!(matches!(
        CharacterFile::parse(&bytes),
        Err(G2dError::Field {
            what: "CHAR pixelFmt",
            ..
        })
    ));
}

#[test]
fn framing_variants_are_opt_in_and_exact() {
    let p = PaletteData::new(TexFmt::Pltt16, false, grad_colors(16));
    let mut bytes = PaletteFile::new(p, None).to_bytes();
    bytes[4..6].copy_from_slice(&[0, 0]);
    assert!(PaletteFile::parse(&bytes).is_err());
    let f = PaletteFile::parse_with(&bytes, &lenient_options()).unwrap();
    assert_eq!(f.frame.byte_order, 0);
    assert_eq!(f.to_bytes(), bytes);
    let g = G2dFile::parse_with(&bytes, &lenient_options()).unwrap();
    assert_eq!(g.to_bytes(), bytes);

    // dataBlocks = 2 with only CHAR present.
    let c = CharacterData::new_2d(1, 1, Bpp::Four, CharacterLayout::Character, vec![0; 32]);
    let mut bytes = CharacterFile::new(c, None).to_bytes();
    bytes[14..16].copy_from_slice(&2u16.to_le_bytes());
    assert!(CharacterFile::parse(&bytes).is_err());
    let f = CharacterFile::parse_with(&bytes, &lenient_options()).unwrap();
    assert_eq!(f.frame.missing_blocks, 1);
    assert_eq!(f.to_bytes(), bytes);
}

#[test]
fn palette_without_raw_data_offset() {
    // A 12-byte PLTT structure (fmt, bExtendedPlt, szByte) followed by the colors.
    let colors = grad_colors(16);
    let mut payload = Vec::new();
    payload.extend_from_slice(&3u32.to_le_bytes());
    payload.extend_from_slice(&0u32.to_le_bytes());
    payload.extend_from_slice(&32u32.to_le_bytes());
    for c in &colors {
        payload.extend_from_slice(&c.to_le_bytes());
    }
    let mut bytes =
        PaletteFile::new(PaletteData::new(TexFmt::Pltt16, false, vec![]), None).to_bytes();
    bytes.truncate(16 + 8);
    bytes.extend_from_slice(&payload);
    let n = bytes.len() as u32;
    bytes[8..12].copy_from_slice(&n.to_le_bytes());
    bytes[20..24].copy_from_slice(&(8 + payload.len() as u32).to_le_bytes());
    let f = PaletteFile::parse(&bytes).unwrap();
    assert!(f.palette().short_header);
    assert_eq!(f.palette().colors, colors);
    assert_eq!(f.to_bytes(), bytes);
    // A mismatched szByte keeps the invalid pRawData an error.
    bytes[32..36].copy_from_slice(&30u32.to_le_bytes());
    assert!(PaletteFile::parse(&bytes).is_err());
}

#[test]
fn swapped_byte_order_mark_is_lenient_only() {
    let p = PaletteData::new(TexFmt::Pltt16, false, grad_colors(16));
    let mut bytes = PaletteFile::new(p, None).to_bytes();
    bytes[4..6].copy_from_slice(&[0xFE, 0xFF]);
    assert!(PaletteFile::parse(&bytes).is_err());
    let f = PaletteFile::parse_with(&bytes, &lenient_options()).unwrap();
    assert_eq!(f.frame.byte_order, nds_nitro::BYTE_ORDER_MARK_SWAPPED);
    assert_eq!(f.to_bytes(), bytes);
}

#[test]
fn files_cut_after_their_content_are_lenient_only() {
    let entries = vec![ScreenEntry::from_u16(1); 32 * 2];
    let s = ScreenData::from_entries(256, 16, ColorMode::Color16x16, ScreenFormat::Text, &entries);
    let full = ScreenFile::new(s).to_bytes();
    // The writer counted 4 bytes the stored file does not have, in fileSize and SCRN size.
    let mut bytes = full.clone();
    let fs = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) + 4;
    let bs = u32::from_le_bytes(bytes[20..24].try_into().unwrap()) + 4;
    bytes[8..12].copy_from_slice(&fs.to_le_bytes());
    bytes[20..24].copy_from_slice(&bs.to_le_bytes());
    assert!(ScreenFile::parse(&bytes).is_err());
    let f = ScreenFile::parse_with(&bytes, &lenient_options()).unwrap();
    assert_eq!(f.frame.declared_file_size, Some(fs));
    assert_eq!(f.screen().entries().len(), entries.len());
    assert_eq!(f.to_bytes(), bytes);
    // The screen data itself must be whole: a cut inside the entries is an error.
    let mut cut = full[..full.len() - 1].to_vec();
    cut[8..12].copy_from_slice(&(fs - 1).to_le_bytes());
    cut[20..24].copy_from_slice(&(bs - 1).to_le_bytes());
    assert!(ScreenFile::parse_with(&cut, &lenient_options()).is_err());

    // A character file whose CHAR padding and declared CPOS block were not stored.
    let c = CharacterData::new_2d(1, 1, Bpp::Four, CharacterLayout::Character, vec![7; 32]);
    let mut bytes = CharacterFile::new(c, None).to_bytes();
    let n = bytes.len() as u32;
    bytes[8..12].copy_from_slice(&(n + 0x20 + 0x10).to_le_bytes());
    bytes[14..16].copy_from_slice(&2u16.to_le_bytes());
    let cs = u32::from_le_bytes(bytes[20..24].try_into().unwrap()) + 0x20;
    bytes[20..24].copy_from_slice(&cs.to_le_bytes());
    assert!(CharacterFile::parse(&bytes).is_err());
    let f = CharacterFile::parse_with(&bytes, &lenient_options()).unwrap();
    assert_eq!(f.frame.missing_blocks, 1);
    assert_eq!(f.to_bytes(), bytes);
    // A declared cut block that would end past fileSize is not this variant.
    let mut bad = bytes.clone();
    bad[8..12].copy_from_slice(&(n + 0x10).to_le_bytes());
    assert!(CharacterFile::parse_with(&bad, &lenient_options()).is_err());
}

#[test]
fn direct_color_bitmap_texels() {
    // Direct-color bitmap, 1x1 character: 64 16-bit texels; red opaque, then transparent.
    let mut data = vec![0u8; 128];
    data[0..2].copy_from_slice(&0x801Fu16.to_le_bytes());
    let mut c = CharacterData::new_2d(1, 1, Bpp::Eight, CharacterLayout::Bitmap, data);
    c.pixel_format = TexFmt::Direct;
    let bytes = CharacterFile::new(c.clone(), None).to_bytes();
    let back = CharacterFile::parse(&bytes).unwrap();
    assert_eq!(back.to_bytes(), bytes);
    let ch = back.characters();
    assert!(ch.is_direct());
    assert_eq!(ch.char_count(), 1);
    assert!(ch.char_indices(0, Some(1)).is_none());
    let r = render_character_sheet(ch, &[], SheetOptions::default()).unwrap();
    assert_eq!((r.image.width, r.image.height), (8, 8));
    assert_eq!(&r.image.rgba[0..4], &[255, 0, 0, 255]);
    assert_eq!(r.image.rgba[7], 0);
    // Character layout keeps rejecting it.
    c.character_format = 0;
    assert!(CharacterFile::parse(&CharacterFile::new(c, None).to_bytes()).is_err());
}

#[test]
fn palette_slot_mask_is_lenient_and_exact() {
    // Two 16-color palettes stored for slots 0 and 15 (mask in the upper half).
    let mut p = PaletteData::new(TexFmt::Pltt16, false, grad_colors(32));
    p.extended = 0x8001_0000;
    let bytes = PaletteFile::new(p, None).to_bytes();
    assert!(PaletteFile::parse(&bytes).is_err());
    let f = PaletteFile::parse_with(&bytes, &lenient_options()).unwrap();
    assert_eq!(f.to_bytes(), bytes);
    assert_eq!(f.palette().slot_mask(), Some(0x8001));
    assert!(!f.palette().is_extended());
    let e = f.expanded_colors();
    assert_eq!(e.len(), 256);
    assert_eq!(&e[240..256], f.palette().palette(1));
    // A mask that does not count the stored palettes is rejected.
    let mut p = PaletteData::new(TexFmt::Pltt16, false, grad_colors(32));
    p.extended = 0x0001_0000;
    let bytes = PaletteFile::new(p, None).to_bytes();
    assert!(PaletteFile::parse_with(&bytes, &lenient_options()).is_err());
}

#[test]
fn block_declared_past_file_end_with_later_blocks_absent_is_lenient_only() {
    let c = CharacterData::new_2d(1, 1, Bpp::Four, CharacterLayout::Character, vec![7; 32]);
    let mut bytes = CharacterFile::new(c, None).to_bytes();
    // dataBlocks 2, CHAR size 0x40 past the file end; fileSize is the stored length.
    bytes[14..16].copy_from_slice(&2u16.to_le_bytes());
    let cs = u32::from_le_bytes(bytes[20..24].try_into().unwrap()) + 0x40;
    bytes[20..24].copy_from_slice(&cs.to_le_bytes());
    assert!(CharacterFile::parse(&bytes).is_err());
    let f = CharacterFile::parse_with(&bytes, &lenient_options()).unwrap();
    assert_eq!(f.frame.missing_blocks, 1);
    assert_eq!(f.to_bytes(), bytes);
}
