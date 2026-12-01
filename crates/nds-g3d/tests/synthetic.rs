//! Synthetic files built through the public model: write → parse → write is stable, the
//! texture decodes, and truncated or corrupted inputs fail without panicking.
use nds_g3d::dict::{DictEntry, ResDict, ResName};
use nds_g3d::tex::{PoolInfo, TexSet};
use nds_g3d::{FileHeader, G3dBlock, G3dFile, Signature};

fn btx0() -> G3dFile {
    // one 8x8 16-color texture at offset 0, one palette at offset 0
    let param: u32 = 3 << 26; // 16-color, S and T size codes 0 (8x8)
    let extra: u32 = 8 | (8 << 11) | (1 << 31);
    let mut tex_data = vec![0u8; 32];
    for (i, b) in tex_data.iter_mut().enumerate() {
        *b = (i as u8 & 0xf) | ((15 - (i as u8 & 0xf)) << 4);
    }
    let pltt_data: Vec<u8> = (0..16u16)
        .flat_map(|c| (c * 0x0421).to_le_bytes())
        .collect();
    let mut td = param.to_le_bytes().to_vec();
    td.extend_from_slice(&extra.to_le_bytes());
    let set = TexSet {
        tex_info: PoolInfo::default(),
        tex4x4_info: PoolInfo::default(),
        pltt_info: PoolInfo::default(),
        dict_tex: ResDict::from_entries(
            8,
            vec![DictEntry {
                name: ResName::new("grey").unwrap(),
                data: td,
            }],
        ),
        dict_pltt: ResDict::from_entries(
            4,
            vec![DictEntry {
                name: ResName::new("grey_pl").unwrap(),
                data: vec![0, 0, 0, 0],
            }],
        ),
        tex_data,
        tex4x4_data: Vec::new(),
        tex4x4_idx: Vec::new(),
        pltt_data,
        gaps: Default::default(),
        empty_offsets: [None; 4],
        size_counts_pools: false,
        size_to_texels: None,
        tex4x4_size_with_idx: false,
        pltt_dict: Default::default(),
        aliases: Vec::new(),
        short_pool: None,
        pltt_dict_overlap: 0,
        offset_base: None,
    };
    G3dFile {
        header: FileHeader {
            signature: Signature(*b"BTX0"),
            byte_order: 0xfeff,
            version: 1,
            file_size: 0,
            header_size: 16,
            data_blocks: 1,
        },
        blocks: vec![G3dBlock::Textures(set)],
        gaps: vec![Vec::new()],
        slack: Vec::new(),
        trailing: Vec::new(),
    }
}

#[test]
fn build_write_parse() {
    let f = btx0();
    let bytes = f.write();
    let back = G3dFile::parse(&bytes).unwrap();
    assert_eq!(back.write(), bytes);
    let t = back.textures().unwrap();
    assert!(t.dict_tex.tree_is_canonical());
    assert_eq!(t.guess_palette(0), Some(0));
    let d = t.decode(0, Some(0)).unwrap();
    assert_eq!((d.image.width, d.image.height), (8, 8));
    // first byte 0xf0: texel 0 = color 0 (black), texel 1 = color 15 (white)
    assert_eq!(&d.image.rgba[0..4], &[0, 0, 0, 255]);
    assert_eq!(&d.image.rgba[4..8], &[123, 123, 123, 255]);
}

#[test]
fn truncation_and_corruption_never_panic() {
    let bytes = btx0().write();
    for n in 0..bytes.len() {
        let mut b = bytes[..n].to_vec();
        // keep fileSize consistent with the cut so the inner parsers are reached
        if n >= 12 {
            b[8..12].copy_from_slice(&(n as u32).to_le_bytes());
        }
        let _ = G3dFile::parse(&b);
    }
    for i in 16..bytes.len() {
        for v in [0x00, 0xff, 0x80] {
            let mut b = bytes.clone();
            b[i] = v;
            if let Ok(f) = G3dFile::parse(&b) {
                let _ = f.write();
                if let Some(t) = f.textures() {
                    for k in 0..t.num_textures() {
                        let _ = t.decode(k, Some(0));
                    }
                }
            }
        }
    }
}

#[test]
fn guess_palette_compares_name_bytes() {
    // A 15-byte non-UTF-8 name: appending "_pl" and cutting to 16 bytes must work on bytes
    // (a lossy string would grow past 16 and the cut could land inside a character).
    let mut f = btx0();
    let G3dBlock::Textures(t) = &mut f.blocks[0] else {
        unreachable!()
    };
    let name: Vec<u8> = (0..15).map(|i| 0x80 + i as u8).collect();
    t.dict_tex.entries[0].name = ResName::from_bytes(&name).unwrap();
    let mut pl = name.clone();
    pl.push(b'_');
    t.dict_pltt.entries[0].name = ResName::from_bytes(&pl).unwrap();
    let bytes = f.write();
    let back = G3dFile::parse(&bytes).unwrap();
    assert_eq!(back.textures().unwrap().guess_palette(0), Some(0));
    // Prefix fallback on raw bytes, ASCII case folded.
    let mut f = btx0();
    let G3dBlock::Textures(t) = &mut f.blocks[0] else {
        unreachable!()
    };
    t.dict_tex.entries[0].name = ResName::from_bytes(b"\xe9GREY").unwrap();
    t.dict_pltt.entries[0].name = ResName::from_bytes(b"\xe9grey_x").unwrap();
    let back = G3dFile::parse(&f.write()).unwrap();
    assert_eq!(back.textures().unwrap().guess_palette(0), Some(0));
}

#[test]
fn tex_header_variants_round_trip() {
    // ofsDict left 0 in one info, and a block size counting only the pools.
    let mut f = btx0();
    let G3dBlock::Textures(t) = &mut f.blocks[0] else {
        unreachable!()
    };
    t.tex4x4_info.ofs_dict_zero = true;
    t.size_counts_pools = true;
    let bytes = f.write();
    assert_eq!(u16::from_le_bytes([bytes[0x14 + 30], bytes[0x14 + 31]]), 0);
    let back = G3dFile::parse(&bytes).unwrap();
    let bt = back.textures().unwrap();
    assert!(bt.tex4x4_info.ofs_dict_zero && !bt.tex_info.ofs_dict_zero);
    assert!(bt.size_counts_pools);
    assert_eq!(back.write(), bytes);
    // A block size holding the file offset of the texel pool.
    let mut f = btx0();
    let G3dBlock::Textures(t) = &mut f.blocks[0] else {
        unreachable!()
    };
    t.size_to_texels = Some(0x14);
    let sized = f.write();
    let back = G3dFile::parse(&sized).unwrap();
    let bt = back.textures().unwrap();
    assert_eq!(bt.size_to_texels, Some(0x14));
    assert!(!bt.size_counts_pools);
    assert_eq!(back.write(), sized);
    // Any other short size is still rejected.
    let mut b = sized.clone();
    b[0x14 + 4] += 4;
    assert!(G3dFile::parse(&b).is_err());
    // A 4x4 size that counts the texel words and the index data together.
    let mut f = btx0();
    let G3dBlock::Textures(t) = &mut f.blocks[0] else {
        unreachable!()
    };
    t.dict_tex.entries[0].data[..4].copy_from_slice(&(5u32 << 26).to_le_bytes());
    t.tex4x4_data = core::mem::take(&mut t.tex_data)[..16].to_vec();
    t.tex4x4_idx = vec![0x11; 8];
    t.tex4x4_size_with_idx = true;
    let combined = f.write();
    assert_eq!(
        u16::from_le_bytes([combined[0x14 + 28], combined[0x14 + 29]]),
        3
    );
    let back = G3dFile::parse(&combined).unwrap();
    let bt = back.textures().unwrap();
    assert!(bt.tex4x4_size_with_idx);
    assert_eq!((bt.tex4x4_data.len(), bt.tex4x4_idx.len()), (16, 8));
    assert_eq!(back.write(), combined);
    // Both offsets 0 is not accepted.
    let mut b = bytes.clone();
    b[0x14 + 14] = 0;
    assert!(G3dFile::parse(&b).is_err());
}
