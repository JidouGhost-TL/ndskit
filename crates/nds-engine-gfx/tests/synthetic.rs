//! Small hand-built files: strict parse, exact write, decode.

use nds_engine_gfx::bldt::{Bldt, Body, Kind};
use nds_engine_gfx::gif::Gif;
use nds_engine_gfx::nimg::{Nimg, PixelType};
use nds_engine_gfx::piff::{hash_name, Piff};
use nds_engine_gfx::rgca::Rgca;

/// A 1×1 GIF89a with a transparent graphic-control index.
const GIF_1X1: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\xff\xff\x00\x00\x00\
!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

#[test]
fn gif_one_pixel() {
    let g = Gif::parse(GIF_1X1).unwrap();
    assert_eq!(g.to_bytes(), GIF_1X1);
    let f = g.frames().unwrap();
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].image.rgba, vec![0, 0, 0, 0]);
    let mut opaque = GIF_1X1.to_vec();
    opaque[0x16] = 0; // graphic control flags: no transparency
    assert_eq!(
        Gif::parse(&opaque).unwrap().frames().unwrap()[0].image.rgba,
        vec![255, 255, 255, 255]
    );
    assert!(Gif::parse(&GIF_1X1[..GIF_1X1.len() - 1]).is_err());
}

fn nimg(ty: u32, w: u32, h: u32, tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut o = b"NIMG".to_vec();
    o.extend_from_slice(&(28 + payload.len() as u32).to_le_bytes());
    o.extend_from_slice(b"IHDR");
    for v in [12, ty, w, h] {
        o.extend_from_slice(&v.to_le_bytes());
    }
    o.extend_from_slice(tag);
    o.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    o.extend_from_slice(payload);
    o
}

#[test]
fn nimg_raw_and_compressed() {
    let raw = nimg(0, 2, 1, b"IPXL", &[0x1F, 0x80, 0xE0, 0x03]);
    let f = Nimg::parse(&raw).unwrap();
    assert_eq!(f.pixel_type, PixelType::Bgr555A1);
    assert_eq!(f.to_bytes(), raw);
    assert_eq!(
        f.to_image().unwrap().rgba,
        vec![255, 0, 0, 255, 0, 255, 0, 0]
    );
    // LZ77 (extended) stream of four 0x7F bytes: header, flags, one literal, one copy.
    let lz = [0x11, 4, 0, 0, 0x40, 0x7F, 0x20, 0x00];
    let c = nimg(2, 2, 2, b"CPXL", &lz);
    let f = Nimg::parse(&c).unwrap();
    assert_eq!(f.to_bytes(), c);
    assert_eq!(
        f.to_image().unwrap().rgba,
        [0x7F, 0x7F, 0x7F, 255].repeat(4)
    );
}

#[test]
fn rgca_one_character() {
    let mut o = b"RGCA\xff\xfe\x00\x01".to_vec();
    o.extend_from_slice(&(16u32 + 32 + 32).to_le_bytes());
    o.extend_from_slice(&[16, 0, 1, 0]);
    o.extend_from_slice(b"RAHC");
    o.extend_from_slice(&(32u32 + 32).to_le_bytes());
    o.extend_from_slice(&[1, 0, 1, 0]);
    for v in [3u32, 0, 0, 32, 0x18] {
        o.extend_from_slice(&v.to_le_bytes());
    }
    o.extend_from_slice(&[0x21; 32]);
    let f = Rgca::parse(&o).unwrap();
    assert_eq!(f.to_bytes(), o);
    assert_eq!(f.characters().char_count(), 1);
    let cut = &o[..o.len() - 4];
    assert!(Rgca::parse(cut).is_err());
    let l = Rgca::parse_lenient(cut).unwrap();
    assert!(l.is_cut());
    assert_eq!(l.to_bytes(), cut);
}

#[test]
fn bldt_plain_palette() {
    let mut o = b"BLDT\0\0\0\0".to_vec();
    o.extend_from_slice(&4u32.to_le_bytes());
    o.extend_from_slice(&[0; 12]);
    o.extend_from_slice(&[0x1F, 0x00, 0xE0, 0x03]);
    let f = Bldt::parse(&o).unwrap();
    assert_eq!(f.to_bytes(), o);
    match Body::parse(Kind::Palette, &f.body).unwrap() {
        Body::Palette(p) => assert_eq!(p.colors, vec![0x001F, 0x03E0]),
        b => panic!("{b:?}"),
    }
    assert!(Body::parse(Kind::Screen, &f.body).is_err());
}

#[test]
fn piff_body_section_and_symbol() {
    let chunk = |k: &[u8; 4], p: &[u8]| {
        let mut c = k.to_vec();
        c.extend_from_slice(&(p.len() as u32).to_le_bytes());
        c.extend_from_slice(p);
        c
    };
    let mut sec = Vec::new();
    sec.extend_from_slice(&0u32.to_le_bytes());
    sec.extend_from_slice(&4u32.to_le_bytes());
    sec.extend_from_slice(&[2, 0, 4, 0]);
    let mut glob = 1u32.to_le_bytes().to_vec();
    glob.extend_from_slice(&1u32.to_le_bytes());
    glob.extend_from_slice(&hash_name(b"INFO", 1).to_le_bytes());
    glob.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    let mut body = b"RBHF".to_vec();
    body.extend(chunk(b"RBHH", &sec));
    body.extend(chunk(b"BODY", b"abcd"));
    body.extend(chunk(b"GLOB", &glob));
    let mut o = b"PIFF".to_vec();
    o.extend_from_slice(&(body.len() as u32).to_le_bytes());
    o.extend(body);
    let f = Piff::parse(&o).unwrap();
    assert_eq!(f.to_bytes(), o);
    let l = f.load().unwrap();
    assert_eq!(l.sections, vec![b"abcd".to_vec()]);
    assert_eq!(l.symbol(b"INFO"), Some((0, 0)));
}
