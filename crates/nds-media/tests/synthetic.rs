//! Hand-built files for every container: parse, check the reported parameters, write back.

use nds_media::{ogg::ogg_crc, Adx, Bink, LabelFile, Media, Mods, Ogg, Riff, Vx};

fn p32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}

#[test]
fn mods_n3_with_codebook() {
    let mut f = b"MODSN3\n\0".to_vec();
    // 2 frames, 256x192, 25 fps, codec 1, 1 track, 16000 Hz, largest 12, codebook, index
    let frames = [(3u16, vec![1u8; 8]), (2u16, vec![2u8; 4])];
    let data_start = 0x34;
    let cb = data_start + 12 + 8;
    let idx = cb + 3124;
    for x in [2u32, 256, 192, 25 << 24] {
        p32(&mut f, x);
    }
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    for x in [16000u32, 12, cb as u32, idx as u32, 1, 0x4548] {
        p32(&mut f, x);
    }
    for (p, pay) in &frames {
        f.extend_from_slice(&p.to_le_bytes());
        f.extend_from_slice(&((pay.len() / 4) as u16).to_le_bytes());
        f.extend_from_slice(pay);
    }
    f.extend(std::iter::repeat_n(0xAB, 3124));
    p32(&mut f, 0);
    p32(&mut f, data_start as u32);
    let m = Mods::parse(&f).unwrap();
    assert_eq!(m.frames.len(), 2);
    assert_eq!(m.audio_packets(), 5);
    assert_eq!(m.fps(), 25.0);
    assert_eq!(m.to_bytes(), f);
    // A wrong largest-frame field is rejected.
    let mut g = f.clone();
    g[0x20] = 13;
    assert!(Mods::parse(&g).is_err());
    // A huge frame count is an error, not a huge reservation.
    let mut g = f.clone();
    g[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Mods::parse(&g).is_err());
}

#[test]
fn vx_without_audio() {
    let mut f = b"VXDS".to_vec();
    let idx = 0x30 + 6;
    for x in [1u32, 256, 192, 15 << 16, 24, 0, 0, 6, 0, idx, 1] {
        p32(&mut f, x);
    }
    f.extend_from_slice(&4u16.to_le_bytes());
    f.extend_from_slice(&[0, 0, 9, 9]);
    p32(&mut f, 0);
    p32(&mut f, 0x30);
    let v = Vx::parse(&f).unwrap();
    assert_eq!(v.fps(), 15.0);
    assert_eq!(v.to_bytes(), f);
    let mut g = f.clone();
    g[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Vx::parse(&g).is_err());
}

#[test]
fn label_file_round_trip() {
    let t = b"#define SEQ_BGM\t0\r\n#define SEQ_SE\t1\r\n#define\tBANK_A\t0\r\n\x1a";
    let l = LabelFile::parse(t).unwrap();
    assert_eq!(l.defines().count(), 3);
    assert_eq!(l.sections().len(), 2);
    assert_eq!(l.to_bytes(), t);
    assert!(LabelFile::parse(b"#define X (0)\r\n").is_err());
}

#[test]
fn adx_looped() {
    let c = 0x3Cu16; // header up to 0x3A, "(c)CRI" at 0x3A..0x40
    let ch = 2u32;
    let samples = 64u32;
    let ds = c as u32 + 4;
    let mut f = vec![0x80, 0, 0, 0, 3, 18, 4, ch as u8];
    f[2..4].copy_from_slice(&c.to_be_bytes());
    f.extend_from_slice(&21819u32.to_be_bytes());
    f.extend_from_slice(&samples.to_be_bytes());
    f.extend_from_slice(&500u16.to_be_bytes());
    f.extend_from_slice(&[4, 0]);
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(&[0, 0x20, 0, 0x20, 0, 0x20, 0, 0x20]);
    f.extend_from_slice(&[0, 0, 0, 1]);
    for x in [1u32, 32, ds + 36, 64, ds + 72] {
        f.extend_from_slice(&x.to_be_bytes());
    }
    f.resize(c as usize - 2, 0);
    f.extend_from_slice(b"(c)CRI");
    f.extend(std::iter::repeat_n(0x11, 2 * 18 * 2));
    f.extend_from_slice(&[0x80, 1, 0, 14]);
    f.extend_from_slice(&[0; 14]);
    let a = Adx::parse(&f).unwrap();
    let l = a.loop_info().unwrap();
    assert_eq!((l.start_sample, l.end_sample), (32, 64));
    assert_eq!(a.to_bytes(), f);
    let mut g = f.clone();
    g[0x2F] ^= 1; // loop start byte off by one
    assert!(Adx::parse(&g).is_err());
}

#[test]
fn bink_header_identities() {
    let mut f = b"BIKi".to_vec();
    p32(&mut f, 0);
    let hlen = 44 + 12 + 3 * 4;
    for x in [2u32, 6, 2, 256, 192, 15, 1, 0, 1, 1000] {
        p32(&mut f, x);
    }
    f.extend_from_slice(&22050u16.to_le_bytes());
    f.extend_from_slice(&0x5000u16.to_le_bytes());
    p32(&mut f, 0);
    for x in [hlen as u32 | 1, hlen as u32 + 6, hlen as u32 + 8] {
        p32(&mut f, x);
    }
    f.extend_from_slice(&[7; 8]);
    let n = (f.len() - 8) as u32;
    f[4..8].copy_from_slice(&n.to_le_bytes());
    let b = Bink::parse(&f).map_err(|e| e.to_string()).unwrap();
    assert_eq!(b.keyframes(), 1);
    assert_eq!(b.to_bytes(), f);
    // Zero padding to a 512-byte multiple is kept; any other tail is not accepted.
    let mut padded = f.clone();
    padded.resize(512, 0);
    let p = Bink::parse(&padded).map_err(|e| e.to_string()).unwrap();
    assert_eq!(p.padding, 512 - f.len());
    assert_eq!(p.to_bytes(), padded);
    let mut odd = f.clone();
    odd.resize(500, 0);
    assert!(Bink::parse(&odd).is_err());
    padded[400] = 1;
    assert!(Bink::parse(&padded).is_err());
}

#[test]
fn ogg_crc_and_pages() {
    // A one-page stream with an empty packet; the CRC is computed with the field zeroed.
    let mut p = b"OggS\0\x06".to_vec();
    p.extend_from_slice(&0u64.to_le_bytes());
    p32(&mut p, 7);
    p32(&mut p, 0);
    p32(&mut p, 0);
    p.extend_from_slice(&[1, 3, b'a', b'b', b'c']);
    let crc = ogg_crc(&p);
    p[22..26].copy_from_slice(&crc.to_le_bytes());
    let o = Ogg::parse(&p).unwrap();
    assert_eq!(o.pages.len(), 1);
    assert_eq!(o.packets(7, 10), vec![b"abc".to_vec()]);
    assert_eq!(o.to_bytes(), p);
    p[30] ^= 1;
    assert!(Ogg::parse(&p).is_err());
}

#[test]
fn riff_wave_pcm_with_trailing_padding() {
    let mut f = b"RIFF".to_vec();
    p32(&mut f, 4 + 8 + 16 + 8 + 3 + 1);
    f.extend_from_slice(b"WAVEfmt ");
    p32(&mut f, 16);
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    p32(&mut f, 8000);
    p32(&mut f, 8000);
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&8u16.to_le_bytes());
    f.extend_from_slice(b"data");
    p32(&mut f, 3);
    f.extend_from_slice(&[0x80, 0xFF, 0x00, 0x00]); // 3 samples + pad
    f.extend_from_slice(&[0xFF; 5]); // ROM padding after the RIFF size
    let r = Riff::parse(&f).unwrap();
    assert_eq!(r.sample_frames(), Some(3));
    assert_eq!(r.trailing.len(), 5);
    assert_eq!(r.to_bytes(), f);
    let (_, _, s) = r.decode().unwrap();
    assert_eq!(s, vec![0, 127 << 8, -128 << 8]);
    assert!(Media::parse(&f).unwrap().unwrap().to_wav().unwrap().is_ok());
}

#[test]
fn malformed_tables_and_sizes_are_errors() {
    // Bink: a middle frame offset past the end of the file.
    let mut f = b"BIKi".to_vec();
    p32(&mut f, 0);
    let hlen = 44 + 12 + 3 * 4;
    for x in [2u32, 6, 2, 256, 192, 15, 1, 0, 1, 1000] {
        p32(&mut f, x);
    }
    f.extend_from_slice(&22050u16.to_le_bytes());
    f.extend_from_slice(&0x5000u16.to_le_bytes());
    p32(&mut f, 0);
    for x in [hlen as u32 | 1, 0x10_0000, hlen as u32 + 8] {
        p32(&mut f, x);
    }
    f.extend_from_slice(&[7; 8]);
    let n = (f.len() - 8) as u32;
    f[4..8].copy_from_slice(&n.to_le_bytes());
    assert!(Bink::parse(&f).is_err());
    // RIFF whose declared size does not reach the form type.
    let mut r = b"RIFF".to_vec();
    p32(&mut r, 2);
    r.extend_from_slice(b"WAVEfmt ");
    assert!(Riff::parse(&r).is_err());
}

#[test]
fn mutated_headers_never_panic() {
    // Each container's magic followed by bytes from a small deterministic generator,
    // with header-sized words forced to edge values.
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let magics: [&[u8]; 9] = [
        b"MODSN3\n\0",
        b"MODSN2\n\0",
        b"VXDS",
        b"#define ",
        b"\x80\x00",
        b"BIKi",
        b"OggS",
        b"RIFF",
        b"KB2a",
    ];
    for m in magics {
        for len in [8usize, 12, 16, 44, 64, 200, 1000] {
            for _ in 0..200 {
                let mut d = m.to_vec();
                while d.len() < len {
                    d.push(next() as u8);
                }
                for k in (4..len.min(64)).step_by(4) {
                    if next() % 4 == 0 && k + 4 <= d.len() {
                        let v = [0u32, u32::MAX, len as u32, (len as u32).wrapping_sub(8)]
                            [(next() % 4) as usize];
                        d[k..k + 4].copy_from_slice(&v.to_le_bytes());
                    }
                }
                if let Ok(Some(media)) = Media::parse(&d) {
                    let _ = media.to_bytes();
                    let _ = media.info();
                    let _ = media.to_wav();
                }
            }
        }
    }
}

fn fmv_bytes(flags: u32, tracks: &[(u32, [u8; 4])], chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(b"FMV!");
    v.extend_from_slice(&0x113u16.to_le_bytes());
    v.extend_from_slice(&30u16.to_le_bytes());
    v.extend_from_slice(&256u16.to_le_bytes());
    v.extend_from_slice(&144u16.to_le_bytes());
    v.extend_from_slice(&2u32.to_le_bytes());
    v.extend_from_slice(&0x1234u32.to_le_bytes());
    v.extend_from_slice(&0x0f00u16.to_le_bytes());
    v.extend_from_slice(&flags.to_le_bytes());
    v.extend_from_slice(&0x0f9eu32.to_le_bytes());
    if flags & 4 != 0 {
        v.extend_from_slice(&(tracks.len() as u16).to_le_bytes());
    }
    for (rate, b) in tracks {
        v.extend_from_slice(&rate.to_le_bytes());
        v.extend_from_slice(b);
    }
    for (tag, p) in chunks {
        v.extend_from_slice(*tag);
        v.extend_from_slice(&(p.len() as u32).to_le_bytes());
        v.extend_from_slice(p);
    }
    v
}

#[test]
fn fmv_round_trips_and_rejects_malformed() {
    use nds_media::{Fmv, Kind};
    let d = fmv_bytes(
        4,
        &[(12000, [1, 0, 1, 0x10])],
        &[(b"FMA\0", &[1, 2, 3]), (b"FMVk", &[9; 7]), (b"FMVn", &[])],
    );
    let m = Media::parse(&d).unwrap().unwrap();
    assert_eq!(m.kind(), Kind::Fmv);
    assert_eq!(m.to_bytes(), d);
    let Media::Fmv(f) = m else { panic!() };
    assert_eq!(f.chunk_counts(), [1, 0, 1, 1, 0]);
    assert_eq!(f.tracks.len(), 1);
    // no track table at all
    let d0 = fmv_bytes(0, &[], &[(b"FMVd", &[5; 4])]);
    assert_eq!(Fmv::parse(&d0).unwrap().to_bytes(), d0);
    // a stream that does not end at the end of the file
    let mut cut = d.clone();
    cut.pop();
    assert!(Fmv::parse(&cut).is_err());
    let mut extra = d.clone();
    extra.extend_from_slice(&[0, 0, 0]);
    assert!(Fmv::parse(&extra).is_err());
    // unsupported version, wrong header size, truncated header
    let mut v = d.clone();
    v[4] = 0x14;
    assert!(Fmv::parse(&v).is_err() && !Fmv::probe(&v));
    let mut h = d.clone();
    h[6] = 32;
    assert!(Fmv::parse(&h).is_err());
    assert!(Fmv::parse(&d[..20]).is_err());
    assert!(Fmv::parse(&[0x5a; 64]).is_err());
}
