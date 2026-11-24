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
    let c = CharacterData::new_2d(4, 4, Bpp::Four, CharacterLayout::Character, vec![0; 32]);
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
