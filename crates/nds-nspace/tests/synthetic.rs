//! A hand-built `BDL0` file: parse, bindings, exact rewrite, rejections.
use nds_nspace::ModelFile;

fn file(version: u16) -> Vec<u8> {
    // One model: hash, counts (1 material, 1 texture, 1 palette binding), offsets at
    // +0x30/+0x34/+0x38, then one 16-byte-name binding of each kind with one material.
    let mut m = vec![0u8; 0x40];
    m[..4].copy_from_slice(&0x1234_5678u32.to_le_bytes());
    m[5] = 1;
    m[6] = 1;
    m[7] = 1;
    m[0x30..0x34].copy_from_slice(&0x40u32.to_le_bytes());
    m[0x34..0x38].copy_from_slice(&0x40u32.to_le_bytes());
    m[0x38..0x3c].copy_from_slice(&0x58u32.to_le_bytes());
    for name in ["tex", "tex_pl"] {
        let mut n = [0u8; 16];
        n[..name.len()].copy_from_slice(name.as_bytes());
        m.extend_from_slice(&n);
        m.extend_from_slice(&1u16.to_le_bytes());
        m.extend_from_slice(&20u16.to_le_bytes());
        m.extend_from_slice(&[0, 0, 0, 0]);
    }
    let mut set = 1u16.to_le_bytes().to_vec();
    set.extend_from_slice(&0u16.to_le_bytes());
    set.extend_from_slice(&8u32.to_le_bytes());
    set.extend_from_slice(&m);
    let mut d = b"BDL0".to_vec();
    d.extend_from_slice(&0xfeffu16.to_le_bytes());
    d.extend_from_slice(&version.to_le_bytes());
    d.extend_from_slice(&((0x1c + set.len()) as u32).to_le_bytes());
    d.extend_from_slice(&16u16.to_le_bytes());
    d.extend_from_slice(&3u16.to_le_bytes());
    d.extend_from_slice(&0x1cu32.to_le_bytes());
    d.extend_from_slice(&[0; 8]);
    d.extend_from_slice(&set);
    d
}

#[test]
fn model_set_and_bindings() {
    let d = file(2);
    let f = ModelFile::parse(&d).unwrap();
    assert_eq!(f.to_bytes(), d);
    assert_eq!(f.models.len(), 1);
    assert_eq!(f.models[0].name_hash(), 0x1234_5678);
    let pairs = f.models[0].texture_pairs(2).unwrap();
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].0.as_str_lossy(), "tex");
    assert_eq!(pairs[0].1.unwrap().as_str_lossy(), "tex_pl");
}

#[test]
fn rejects_bad_headers() {
    let mut d = file(2);
    d[8] ^= 1;
    assert!(ModelFile::parse(&d).is_err());
    let mut d = file(2);
    d[0x14] = 4; // TEX0 offset without a TEX0 block
    assert!(ModelFile::parse(&d).is_err());
}
