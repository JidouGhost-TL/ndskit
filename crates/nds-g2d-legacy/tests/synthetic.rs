//! Synthetic fixtures built from the documented layouts.
use nds_g2d::Bpp;
use nds_g2d_legacy::nc::{BitMode, NcBlock, TextBlock};
use nds_g2d_legacy::raw::{
    NbfKind, NbfSet, NtfSet, RawCharacters, RawPalette, RawPaletteIndex, RawScreen, RawTexels,
};
use nds_g2d_legacy::{FramedBody, FramedFile, NcFile, NcKind};

fn block(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut o = kind.to_vec();
    o.extend_from_slice(&((payload.len() + 8) as u32).to_le_bytes());
    o.extend_from_slice(payload);
    o
}

fn file(sig: &[u8; 4], version: u16, blocks: &[Vec<u8>]) -> Vec<u8> {
    let body: usize = blocks.iter().map(Vec::len).sum();
    let mut o = sig.to_vec();
    o.extend_from_slice(&0xFEFFu16.to_le_bytes());
    o.extend_from_slice(&version.to_le_bytes());
    o.extend_from_slice(&((16 + body) as u32).to_le_bytes());
    o.extend_from_slice(&16u16.to_le_bytes());
    o.extend_from_slice(&(blocks.len() as u16).to_le_bytes());
    for b in blocks {
        o.extend_from_slice(b);
    }
    o
}

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn ncg(w: u32, h: u32) -> Vec<u8> {
    let mut chr = u32s(&[w, h, 0]);
    chr.extend(vec![0x21; (w * h * 32) as usize]);
    let mut attr = u32s(&[w, h]);
    attr.extend(vec![1; (w * h) as usize]);
    attr.extend(vec![0; (4 - (w * h) as usize % 4) % 4]);
    file(
        b"NCCG",
        0x0100,
        &[
            block(b"CHAR", &chr),
            block(b"ATTR", &attr),
            block(b"LINK", b"a.ncl\0\0\0"),
            block(b"CMNT", &[0; 4]),
        ],
    )
}

#[test]
fn ncg_round_trip_and_fields() {
    let data = ncg(3, 1);
    let f = NcFile::parse(&data).unwrap();
    assert_eq!(f.kind, NcKind::Character);
    let c = f.char_block().unwrap();
    assert_eq!((c.width, c.height, c.bit_mode), (3, 1, BitMode::Color16x16));
    assert_eq!(f.attr().unwrap().padding, vec![0]);
    assert_eq!(f.link().unwrap().as_lossy_str(), "a.ncl");
    assert_eq!(f.to_bytes(), data);
    // Edits re-encode with new sizes.
    let mut g = f.clone();
    g.blocks[2] = NcBlock::Link(TextBlock::new(b"palette.ncl"));
    let back = NcFile::parse(&g.to_bytes()).unwrap();
    assert_eq!(back.link().unwrap().text, b"palette.ncl");
}

#[test]
fn ncg_strictness() {
    // Missing required ATTR.
    let mut chr = u32s(&[1, 1, 0]);
    chr.extend(vec![0; 32]);
    let d = file(
        b"NCCG",
        0x0100,
        &[block(b"CHAR", &chr), block(b"LINK", b"x\0\0\0")],
    );
    assert!(NcFile::parse(&d).is_err());
    // CharData shorter than width*height characters.
    let mut d = ncg(2, 2);
    d[0x18] = 3;
    assert!(NcFile::parse(&d).is_err());
    // A block the chapter does not list.
    let d = file(b"NCCL", 0x0100, &[block(b"SCRN", &[0; 4])]);
    assert!(NcFile::parse(&d).is_err());
}

#[test]
fn ncl_modes() {
    let mut p = u32s(&[256, 16]);
    p.extend(vec![0; 4096 * 2]);
    let d = file(b"NCCL", 0x0100, &[block(b"PALT", &p)]);
    let f = NcFile::parse(&d).unwrap();
    assert_eq!(f.palette().unwrap().colors.len(), 4096);
    assert_eq!(f.to_bytes(), d);
    let mut p = u32s(&[16, 2]);
    p.extend(vec![0; 64]);
    assert!(NcFile::parse(&file(b"NCCL", 0x0100, &[block(b"PALT", &p)])).is_err());
}

#[test]
fn nce_cells_animations() {
    // One cell with one 16x16 OBJ at (-8,-8).
    let mut cell = u32s(&[1, 1]);
    cell.extend_from_slice(&(-8i16).to_le_bytes());
    cell.extend_from_slice(&(-8i16).to_le_bytes());
    cell.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 3]);
    cell.extend_from_slice(&5u16.to_le_bytes());
    cell.extend_from_slice(&[0, 0]);
    let nested = u32s(&[1, 1, 0]);
    let mut anim = u32s(&[1, 0, 0, 1]);
    anim.extend_from_slice(&0u16.to_le_bytes());
    anim.extend_from_slice(&4u16.to_le_bytes());
    anim.extend(u32s(&[
        0f32.to_bits(),
        1f32.to_bits(),
        1f32.to_bits(),
        0,
        0,
    ]));
    let actl = u32s(&[1, 1, 0, 1f32.to_bits()]);
    let mut labl = u32s(&[1]);
    labl.extend(b"walk".iter().copied().chain(std::iter::repeat_n(0, 60)));
    let d = file(
        b"NCOB",
        0x0104,
        &[
            block(b"CELL", &cell),
            block(b"CNUM", &nested),
            block(b"GRP ", &nested),
            block(b"ANIM", &anim),
            block(b"ACTL", &actl),
            block(b"MODE", &u32s(&[0, 0])),
            block(b"LABL", &labl),
            block(b"LINK", b"a.ncg\0\0\0"),
        ],
    );
    let f = NcFile::parse(&d).unwrap();
    let obj = f.cells().unwrap().cells[0][0];
    assert_eq!(
        (
            obj.x,
            obj.y,
            obj.dimensions(),
            obj.color_param,
            obj.char_name
        ),
        (-8, -8, Some((16, 16)), 3, 5)
    );
    assert_eq!(f.labels().unwrap().label(0).as_deref(), Some("walk"));
    assert_eq!(
        f.animations().unwrap().animations[0].frames[0].wait_frames,
        4
    );
    assert_eq!(f.to_bytes(), d);
    let j = nds_g2d_legacy::json::nc_to_json(&f);
    assert_eq!(j["format"], "NCOB");
    // ACTL must have one entry per animation.
    let bad = file(
        b"NCOB",
        0x0104,
        &[
            block(b"CELL", &cell),
            block(b"CNUM", &nested),
            block(b"GRP ", &nested),
            block(b"ANIM", &anim),
            block(b"ACTL", &u32s(&[0])),
            block(b"MODE", &u32s(&[0, 0])),
            block(b"LABL", &labl),
            block(b"LINK", b"a.ncg\0\0\0"),
        ],
    );
    assert!(NcFile::parse(&bad).is_err());
}

#[test]
fn nbf_inference() {
    // Banner icon: 512 bytes of characters and a 16-color palette.
    let icon = NbfSet {
        palette: Some(RawPalette::parse(&[0x1F; 32]).unwrap()),
        characters: Some(RawCharacters::parse(&[0x11; 512]).unwrap()),
        screen: None,
    };
    let s = icon.infer().unwrap();
    assert_eq!(
        (s.kind, s.bpp, s.width, s.height),
        (NbfKind::CharactersOnly, Bpp::Four, 32, 32)
    );
    assert_eq!(icon.render(&s).unwrap().image.width, 32);
    // 32x24 text screen, 256-color palette, names fit 8bpp.
    let screen: Vec<u8> = (0..768u16).flat_map(|i| (i % 4).to_le_bytes()).collect();
    let bg = NbfSet {
        palette: Some(RawPalette::parse(&[0; 512]).unwrap()),
        characters: Some(RawCharacters::parse(&[0; 256]).unwrap()),
        screen: Some(RawScreen::parse(&screen).unwrap()),
    };
    let s = bg.infer().unwrap();
    assert_eq!(
        (s.kind, s.bpp, s.width, s.height),
        (NbfKind::Palette256, Bpp::Eight, 256, 192)
    );
    // Palette numbers above 0 with a 512-byte palette: 16-color palettes.
    let screen: Vec<u8> = (0..768u16)
        .flat_map(|i| ((i % 4) | 0x1000).to_le_bytes())
        .collect();
    let bg = NbfSet {
        screen: Some(RawScreen::parse(&screen).unwrap()),
        ..bg
    };
    assert_eq!(bg.infer().unwrap().bpp, Bpp::Four);
    // Raw files keep their bytes exactly.
    assert!(RawCharacters::parse(&[0; 33]).is_err());
    assert!(RawPalette::parse(&[0; 3]).is_err());
}

#[test]
fn ntf_inference() {
    // tex4x4: index file half the texel file.
    let set = NtfSet {
        texels: Some(RawTexels::parse(&[0; 1024]).unwrap()),
        palette: Some(vec![0; 64]),
        index: Some(RawPaletteIndex::parse(&[0; 512]).unwrap()),
    };
    let s = set.infer().unwrap();
    assert_eq!((s.format.name(), s.width, s.height), ("comp4x4", 64, 64));
    assert_eq!(set.render(&s).unwrap().width, 64);
    // 16 colors, nibbles within range: palette16, 32x32.
    let set = NtfSet {
        texels: Some(RawTexels::parse(&[0x21; 512]).unwrap()),
        palette: Some(vec![0; 32]),
        index: None,
    };
    let s = set.infer().unwrap();
    assert_eq!((s.format.name(), s.width, s.height), ("pltt16", 32, 32));
    // 8 colors with alpha in the top bits: a5i3.
    let set = NtfSet {
        texels: Some(RawTexels::parse(&[0xF9; 256]).unwrap()),
        palette: Some(vec![0; 16]),
        index: None,
    };
    assert_eq!(set.infer().unwrap().format.name(), "a5i3");
    // No palette: direct.
    let set = NtfSet {
        texels: Some(RawTexels::parse(&[0; 128]).unwrap()),
        palette: None,
        index: None,
    };
    assert_eq!(set.infer().unwrap().format.name(), "direct");
}

#[test]
fn framed_exact() {
    // Blocks that chain.
    let d = file(
        b"NTPL",
        0x0100,
        &[block(b"PALT", &[1, 0, 0, 0, 0x1F, 0x7C, 0, 0])],
    );
    let f = FramedFile::parse(&d).unwrap();
    assert!(matches!(f.body, FramedBody::Blocks { .. }));
    assert_eq!(f.to_bytes(), d);
    let p = nds_g2d_legacy::CountedPalette::parse(&f.block(b"PALT").unwrap().payload).unwrap();
    assert_eq!(p.colors, vec![0x7C1F]);
    // A longer header whose blocks do not chain is kept opaque.
    let mut d = b"DSFT".to_vec();
    d.extend_from_slice(&0xFEFFu16.to_le_bytes());
    d.extend_from_slice(&0x0100u16.to_le_bytes());
    d.extend_from_slice(&40u32.to_le_bytes());
    d.extend_from_slice(&32u16.to_le_bytes());
    d.extend_from_slice(&3u16.to_le_bytes());
    d.extend(vec![7; 24]);
    let f = FramedFile::parse(&d).unwrap();
    assert!(matches!(f.body, FramedBody::Opaque(_)));
    assert_eq!(f.to_bytes(), d);
    assert!(FramedFile::parse(&d[..10]).is_err());
}

#[test]
fn size_prefixed_nbf_set() {
    use nds_g2d_legacy::NbfSet;
    // 2 characters (4bpp), 16 colors, a 2x1 screen: each file behind its wrapper.
    let chars: Vec<u8> = (0..64u8).collect();
    let pal: Vec<u8> = (0..32u8).collect();
    let scr: Vec<u8> = [0u16, 1].iter().flat_map(|e| e.to_le_bytes()).collect();
    let pre = |b: &[u8]| {
        let mut v = (b.len() as u32).to_le_bytes().to_vec();
        v.extend_from_slice(b);
        v
    };
    let mut scr_h = 2u16.to_le_bytes().to_vec();
    scr_h.extend_from_slice(&1u16.to_le_bytes());
    scr_h.extend_from_slice(&scr);
    let (c, p) = (pre(&chars), pre(&pal));
    let (set, prefixed) = NbfSet::from_files(Some(&p), Some(&c), Some(&scr_h));
    assert!(prefixed);
    assert_eq!(set.characters.as_ref().unwrap().to_bytes(), c);
    assert_eq!(set.palette.as_ref().unwrap().to_bytes(), p);
    assert_eq!(set.screen.as_ref().unwrap().to_bytes(), scr_h);
    let shape = set.infer().unwrap();
    assert_eq!((shape.width, shape.height), (16, 8));
    // Plain ntexconv files are never read as prefixed.
    let (_, prefixed) = NbfSet::from_files(Some(&pal), Some(&chars), Some(&scr));
    assert!(!prefixed);
}

#[test]
fn stripped_files_read_leniently() {
    // CHAR alone: rejected strictly, accepted leniently, written back exactly.
    let mut chr = u32s(&[1, 1, 0]);
    chr.extend(vec![0x12; 32]);
    let d = file(b"NCCG", 0x0100, &[block(b"CHAR", &chr)]);
    assert!(NcFile::parse(&d).is_err());
    let f = NcFile::parse_lenient(&d).unwrap();
    assert_eq!(f.missing_required(), vec!["ATTR", "LINK"]);
    assert_eq!(f.to_bytes(), d);
    // A complete file reports nothing missing.
    assert!(NcFile::parse_lenient(&ncg(1, 1))
        .unwrap()
        .missing_required()
        .is_empty());
    // The data block itself is still required.
    let d = file(b"NCCG", 0x0100, &[block(b"LINK", b"x\0\0\0")]);
    assert!(NcFile::parse_lenient(&d).is_err());
}

#[test]
fn cut_files_read_leniently() {
    // CHAR stored alone while FileSize and BlockCount count three more blocks.
    let mut chr = u32s(&[1, 1, 0]);
    chr.extend(vec![0x34; 32]);
    let mut d = file(b"NCCG", 0x0100, &[block(b"CHAR", &chr)]);
    let n = d.len() as u32;
    d[8..12].copy_from_slice(&(n + 0x40).to_le_bytes());
    d[14..16].copy_from_slice(&4u16.to_le_bytes());
    assert!(NcFile::parse(&d).is_err());
    let f = NcFile::parse_lenient(&d).unwrap();
    assert_eq!(f.frame.declared_file_size, Some(n + 0x40));
    assert_eq!(f.frame.missing_blocks, 3);
    assert_eq!(f.to_bytes(), d);
    // A stored block that runs past the buffer is not this form.
    let mut bad = d.clone();
    bad[20..24].copy_from_slice(&(chr.len() as u32 + 12).to_le_bytes());
    assert!(NcFile::parse_lenient(&bad).is_err());
}
