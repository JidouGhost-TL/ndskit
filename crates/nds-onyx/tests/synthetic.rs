//! Hand-built objects of every layout: parse, fields, exact rewrite, decode.
use nds_onyx::scene::Scene;
use nds_onyx::{gltf, render, MeshLayout, Object, PartTexture, TexelData};

fn name(s: &str) -> Vec<u8> {
    let mut v = (s.len() as u32).to_le_bytes().to_vec();
    v.extend_from_slice(s.as_bytes());
    v
}

fn obj(sig: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let mut v = sig.to_vec();
    for p in parts {
        v.extend_from_slice(p);
    }
    v
}

fn exact(d: &[u8]) -> Object {
    let o = Object::parse(d).unwrap();
    assert_eq!(o.to_bytes(), d);
    o
}

#[test]
fn palette_layouts() {
    let d = obj(b"TTLP", &[&4u32.to_le_bytes(), &[0x1f, 0, 0xe0, 0x03]]);
    let Object::Palette(p) = exact(&d) else {
        panic!()
    };
    assert_eq!(p.colors(), vec![0x001f, 0x03e0]);
    assert_eq!(p.extra, None);
    let d = obj(b"TTLP", &[&2u32.to_le_bytes(), &[0xff, 0x7f], &[1, 0]]);
    let Object::Palette(p) = exact(&d) else {
        panic!()
    };
    assert_eq!(p.extra, Some(1));
    // one byte too many fits neither layout
    let d = obj(b"TTLP", &[&2u32.to_le_bytes(), &[0xff, 0x7f, 0]]);
    assert!(Object::parse(&d).is_err());
}

#[test]
fn texels_plain_and_flagged() {
    // 8x8 4-color texels: 16 bytes
    let tex = [0x1bu8; 16];
    let tail = [
        &3u32.to_le_bytes()[..],
        &8u16.to_le_bytes(),
        &8u16.to_le_bytes(),
    ]
    .concat();
    let tail2 = [
        &2u32.to_le_bytes()[..],
        &8u16.to_le_bytes(),
        &8u16.to_le_bytes(),
    ]
    .concat();
    let d = obj(b"LXET", &[&16u32.to_le_bytes(), &tex, &tail2]);
    let Object::Texels(t) = exact(&d) else {
        panic!()
    };
    assert!(!t.compressed());
    assert_eq!(t.texels().unwrap(), tex);
    let img = render::decode(&t, None, None, 0).unwrap().image;
    assert_eq!((img.width, img.height), (8, 8));
    // the same texels as an LZ77 stream, flagged
    let lz = nds_compress::encode(0x10, &[0x11; 32]).unwrap();
    let d = obj(
        b"LXET",
        &[
            &32u32.to_le_bytes(),
            &1u32.to_le_bytes(),
            &(lz.len() as u32).to_le_bytes(),
            &lz,
            &tail,
        ],
    );
    let Object::Texels(t) = exact(&d) else {
        panic!()
    };
    assert!(matches!(t.data, TexelData::Flagged { compressed: 1, .. }));
    assert_eq!(t.texels().unwrap(), vec![0x11; 32]);
    // and unflagged (the size differs from the texel size)
    let d = obj(b"LXET", &[&(lz.len() as u32).to_le_bytes(), &lz, &tail]);
    let Object::Texels(t) = exact(&d) else {
        panic!()
    };
    assert!(t.compressed());
    assert_eq!(t.texels().unwrap(), vec![0x11; 32]);
}

#[test]
fn texels_4x4_with_index_name() {
    let tail = [
        &5u32.to_le_bytes()[..],
        &8u16.to_le_bytes(),
        &8u16.to_le_bytes(),
    ]
    .concat();
    let d = obj(
        b"LXET",
        &[
            &16u32.to_le_bytes(),
            &[0; 16],
            &tail,
            &name("3d/texture/a_pltidx"),
        ],
    );
    let Object::Texels(t) = exact(&d) else {
        panic!()
    };
    assert_eq!(t.index.unwrap().rom_path().unwrap(), "/3d/texture/a_pltidx");
}

#[test]
fn texture_two_and_three_names() {
    let d = obj(
        b"TXET",
        &[
            &name("3d/texture/a_texel"),
            &name("3d/palette/a"),
            &0x0003_0000u32.to_le_bytes(),
        ],
    );
    let Object::Texture(t) = exact(&d) else {
        panic!()
    };
    assert_eq!(t.extra, None);
    assert_eq!(t.param, 0x30000);
    let d = obj(
        b"TXET",
        &[
            &name("t"),
            &name(""),
            &name(""),
            &0x2000_0000u32.to_le_bytes(),
        ],
    );
    let Object::Texture(t) = exact(&d) else {
        panic!()
    };
    assert!(t.palette.is_null());
    assert!(t.extra.is_some());
}

#[test]
fn mesh_layouts() {
    let part_tail = [
        &0u32.to_le_bytes()[..],
        &[0xff, 0x7f, 0, 0, 0, 0, 0, 0],
        &name(""),
    ]
    .concat();
    let d = obj(
        b"HSEM",
        &[
            &[1],
            &name("3d\\geometry\\a"),
            &name("tx"),
            &name("pl"),
            &part_tail,
        ],
    );
    let Object::Mesh(m) = exact(&d) else { panic!() };
    assert_eq!(m.layout, MeshLayout::Inline);
    assert_eq!(m.parts[0].geometry.rom_path().unwrap(), "/3d/geometry/a");
    assert!(matches!(m.parts[0].texture, PartTexture::Inline { .. }));
    let d = obj(
        b"HSEM",
        &[
            &2u32.to_le_bytes(),
            &name("g1"),
            &name("t1"),
            &part_tail,
            &name("g2"),
            &name(""),
            &part_tail,
        ],
    );
    let Object::Mesh(m) = exact(&d) else { panic!() };
    assert_eq!(m.layout, MeshLayout::Referenced);
    assert_eq!(m.parts.len(), 2);
}

#[test]
fn geometry_to_gltf() {
    // BEGIN_VTXS(triangles), VTX_16 x3, END
    let mut dl = vec![0x40, 0x23, 0x23, 0x23];
    dl.extend_from_slice(&0u32.to_le_bytes());
    for v in [[0i16, 0, 0], [0x1000, 0, 0], [0, 0x1000, 0]] {
        dl.extend_from_slice(&(v[0] as u16 as u32 | (v[1] as u16 as u32) << 16).to_le_bytes());
        dl.extend_from_slice(&(v[2] as u16 as u32).to_le_bytes());
    }
    dl.extend_from_slice(&[0x41, 0, 0, 0]);
    let d = obj(b"MOEG", &[&(dl.len() as u32).to_le_bytes(), &dl]);
    let Object::Geometry(g) = exact(&d) else {
        panic!()
    };
    let e = gltf::export(&[gltf::Part {
        name: "t".into(),
        commands: g.commands().unwrap(),
        texture: None,
        color: None,
    }]);
    assert_eq!(e.triangles, 1);
    assert_eq!(&e.glb[..4], b"glTF");
}

#[test]
fn scene_blocks() {
    let mut d = b"SE3B".to_vec();
    d.extend_from_slice(&0xfeffu16.to_le_bytes());
    d.extend_from_slice(&1u16.to_le_bytes());
    d.extend_from_slice(&0x34u32.to_le_bytes());
    d.extend_from_slice(&0x14u16.to_le_bytes());
    d.extend_from_slice(&2u16.to_le_bytes());
    d.extend_from_slice(&0x14u32.to_le_bytes());
    for (k, p) in [(0u32, [1u32, 0x24]), (0x1d, [1000, 0])] {
        d.extend_from_slice(&k.to_le_bytes());
        d.extend_from_slice(&16u32.to_le_bytes());
        for w in p {
            d.extend_from_slice(&w.to_le_bytes());
        }
    }
    let s = Scene::parse(&d).unwrap();
    assert_eq!(s.blocks.len(), 2);
    assert_eq!(s.root, 0);
    assert_eq!(s.to_bytes(), d);
    // a wrong count is rejected
    d[0xe] = 3;
    assert!(Scene::parse(&d).is_err());
}

#[test]
fn foreign_files_are_rejected() {
    assert!(Object::parse(b"HSEM\x32\x00\x00\x00\x80\x00\x00\x00\x80\xe7\x00\x00").is_err());
    assert!(Object::parse(b"XXXX").is_err());
}

#[test]
fn later_layouts() {
    // TTLP: colors, then bytes the reader never consumes.
    let d = obj(b"TTLP", &[&2u32.to_le_bytes(), &[0xff, 0x7f], b"tail"]);
    let Object::Palette(p) = exact(&d) else {
        panic!()
    };
    assert_eq!(p.unread, b"tail");
    // LXET: texels, format, size, then the palette name (any format but 4x4).
    let d = obj(
        b"LXET",
        &[
            &2u32.to_le_bytes(),
            &[0x10, 0x32],
            &3u32.to_le_bytes(),
            &2u16.to_le_bytes(),
            &2u16.to_le_bytes(),
            &name("3d/palette/p"),
        ],
    );
    let Object::Texels(t) = exact(&d) else {
        panic!()
    };
    assert_eq!(t.palette.unwrap().rom_path().unwrap(), "/3d/palette/p");
    assert!(t.index.is_none());
    let part_tail = [
        &0u32.to_le_bytes()[..],
        &[0xff, 0x7f, 0, 0, 0, 0, 0, 0],
        &name(""),
    ]
    .concat();
    // HSEM: u8 count, geometry name, texel name alone.
    let d = obj(
        b"HSEM",
        &[
            &[1],
            &name("3d/geometry/g"),
            &name("3d/texture/t"),
            &part_tail,
        ],
    );
    let Object::Mesh(m) = exact(&d) else { panic!() };
    assert_eq!(m.layout, MeshLayout::TexelNamed);
    assert!(matches!(m.parts[0].texture, PartTexture::Texel(_)));
    // HSEM: u8 count, mode 0, geometry key per part, geometry objects after the parts.
    let geometry = [
        &b"MOEG"[..],
        &4u32.to_le_bytes(),
        &[0x41, 0, 0, 0],
        &nds_onyx::GEOMETRY_END.to_le_bytes(),
    ]
    .concat();
    let keyed_part = [
        &0x1234_5678u32.to_le_bytes()[..],
        &name("t"),
        &name("p"),
        &part_tail,
    ]
    .concat();
    let d = obj(b"HSEM", &[&[1], &0u32.to_le_bytes(), &keyed_part]);
    let Object::Mesh(m) = exact(&d) else { panic!() };
    assert_eq!(m.layout, MeshLayout::Keyed);
    assert_eq!(m.parts[0].geometry_key, Some(0x1234_5678));
    assert!(m.embedded.is_empty());
    let d = obj(
        b"HSEM",
        &[&[1], &0u32.to_le_bytes(), &keyed_part, &geometry],
    );
    let Object::Mesh(m) = exact(&d) else { panic!() };
    assert_eq!(m.embedded, vec![vec![0x41, 0, 0, 0]]);
    // HSEM: mode 1, geometry inline in each part.
    let d = obj(
        b"HSEM",
        &[
            &[1],
            &1u32.to_le_bytes(),
            &geometry,
            &name("t"),
            &name("p"),
            &part_tail,
        ],
    );
    let Object::Mesh(m) = exact(&d) else { panic!() };
    assert_eq!(m.layout, MeshLayout::Embedded);
    assert_eq!(
        m.parts[0].display_list.as_deref(),
        Some(&[0x41, 0, 0, 0][..])
    );
    // A wrong end word is rejected.
    let mut bad = d.clone();
    let at = 4 + 1 + 4 + 4 + 4 + 4;
    bad[at] ^= 1;
    assert!(Object::parse(&bad).is_err());
}
