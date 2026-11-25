//! Hand-built 2D objects (`JBOA`, `SLBT`, `" PMB"`): parse, fields, byte-identical write, revision choice.

use nds_onyx::sprite::{aobj, bmp, tbls, Aobj, Bmp, Sprite, Tbls};

fn s(v: &mut Vec<u8>, t: &[u8]) {
    v.extend_from_slice(&(t.len() as u32).to_le_bytes());
    v.extend_from_slice(t);
}

#[test]
fn aobj_base_revision() {
    let mut d = b"JBOA".to_vec();
    d.extend_from_slice(&[0x00, 0x02, 0x11, 0x01, 0x01, 0x00]);
    s(&mut d, b"2d/animation/x.atb");
    d.extend_from_slice(&1u32.to_le_bytes());
    s(&mut d, b"2d/palette/x");
    d.extend_from_slice(&1u32.to_le_bytes()); // animations
    d.extend_from_slice(&[3, 0]);
    d.extend_from_slice(&1u32.to_le_bytes()); // frames
    d.extend_from_slice(&1u32.to_le_bytes()); // parts
    d.extend_from_slice(&[0xf1, 0x04, 0xf1, 0x81, 0, 0]);
    d.extend_from_slice(&0u32.to_le_bytes());
    d.extend_from_slice(&0u32.to_le_bytes());
    let a = Aobj::parse(&d).unwrap();
    assert_eq!(a.revision, aobj::Revision::Base);
    assert_eq!(a.tile_bytes, 0x200);
    assert_eq!(a.animations[0].frames[0].parts, vec![[0x04f1, 0x81f1, 0]]);
    assert_eq!(a.to_bytes(), d);
    d.push(0);
    assert!(Aobj::parse(&d).is_err());
}

#[test]
fn tbls_revisions() {
    let mut sized = b"SLBT".to_vec();
    sized.extend_from_slice(&4u32.to_le_bytes());
    sized.push(0);
    sized.extend_from_slice(&2u32.to_le_bytes());
    sized.extend_from_slice(&1u32.to_le_bytes());
    sized.extend_from_slice(&3u32.to_le_bytes());
    sized.extend_from_slice(&[1, 2, 3, 4]);
    let t = Tbls::parse(&sized).unwrap();
    assert_eq!(t.revision, tbls::Revision::Sized);
    assert_eq!(t.entries, Some(vec![1, 3]));
    assert_eq!(t.to_bytes(), sized);

    let mut plain = b"SLBT".to_vec();
    plain.extend_from_slice(&4u32.to_le_bytes());
    plain.push(0);
    plain.extend_from_slice(&[9, 9, 9, 9]);
    let t = Tbls::parse(&plain).unwrap();
    assert_eq!(t.revision, tbls::Revision::Plain);
    assert_eq!(t.tile_data().unwrap(), vec![9, 9, 9, 9]);
}

#[test]
fn bmp_sized_and_pixels() {
    // LZ77 stream of 4 literal bytes: header, flag byte 0, four literals.
    let stream = [0x10, 4, 0, 0, 0, 1, 2, 3, 4, 0, 0, 0];
    let mut d = b" PMB".to_vec();
    d.extend_from_slice(&(stream.len() as u32).to_le_bytes());
    d.extend_from_slice(&stream);
    d.extend_from_slice(&2i16.to_le_bytes());
    d.extend_from_slice(&2i16.to_le_bytes());
    s(&mut d, b"2d/palette/p");
    let b = Bmp::parse(&d).unwrap();
    assert_eq!(b.revision, bmp::Revision::Sized);
    assert_eq!(b.size, Some((2, 2)));
    assert_eq!(b.pixels().unwrap(), vec![1, 2, 3, 4]);
    let o = Sprite::parse(&d).unwrap().unwrap();
    assert_eq!(o.to_bytes(), d);
}
