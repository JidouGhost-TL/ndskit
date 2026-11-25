//! A hand-built stream: framing checks, byte-identical write, IMA-ADPCM decode.

use nds_sad::Sad;

fn file(codec: u8, data: &[u8], tail: usize) -> Vec<u8> {
    let mut d = vec![0u8; 0x100];
    d[..4].copy_from_slice(b"sadl");
    let len = 0x100 + data.len() + tail;
    d[8..12].copy_from_slice(&(len as u32).to_le_bytes());
    d[0x32] = 1;
    d[0x33] = codec;
    d[0x37] = 0x10;
    d[0x40..0x44].copy_from_slice(&((0x100 + data.len()) as u32).to_le_bytes());
    d[0x44..0x48].copy_from_slice(&(data.len() as u32).to_le_bytes());
    d[0x48..0x4c].copy_from_slice(&0x100u32.to_le_bytes());
    d.extend_from_slice(data);
    d.resize(len, 0);
    d
}

#[test]
fn decodes_ima_block() {
    // Code 7 eight times from predictor 0, index 0.
    let d = file(b't', &[0x77; 16], 16);
    let s = Sad::parse(&d).unwrap();
    assert_eq!(s.to_bytes(), d);
    let pcm = s.decode().unwrap().unwrap();
    assert_eq!(pcm[0].len(), 32);
    // step 7: diff = 7>>3 + 7>>2 + 7>>1 + 7 = 0 + 1 + 3 + 7 = 11
    assert_eq!(pcm[0][0], 11);
    assert!(pcm[0].windows(2).all(|w| w[1] >= w[0]));
    assert!(s.to_wav().unwrap().is_ok());
}

#[test]
fn rejects_bad_framing() {
    let mut d = file(b't', &[0; 16], 0);
    d[0x44] = 15;
    assert!(Sad::parse(&d).is_err());
    let d = file(0xb2, &[0; 16], 3);
    assert!(Sad::parse(&d).is_err());
    let d = file(0xb2, &[0; 16], 0);
    assert!(Sad::parse(&d).unwrap().decode().is_none());
}
