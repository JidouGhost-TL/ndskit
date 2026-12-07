//! Synthetic round trip: a hand-built image (no ROM bytes) with a compressed overlay, an
//! LZ77-compressed NARC, a plain file, a data gap and a zero tail, unpacked and packed
//! back at both levels.

use std::path::PathBuf;

use ndskit::compress::{backward, lz};
use ndskit::fs::{overlay, OverlayEntry};
use ndskit::narc::NarcBuilder;

use super::pack::Level;
use super::*;

fn put32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ndskit-rebuild-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn code(n: usize, seed: u32) -> Vec<u8> {
    // Instruction-like words with repeats, so the backward codec has matches.
    (0..n / 4)
        .flat_map(|i| {
            let w = 0xE590_0000u32 | ((i as u32 * seed) % 0x40) | (((i as u32 / 7) % 5) << 12);
            w.to_le_bytes()
        })
        .collect()
}

/// The image: header, ARM9, ARM7, FNT (`/data.narc`, `/plain.bin`),
/// ARM9 overlay table, FAT, V1 banner, then the overlay and both files.
fn build() -> Vec<u8> {
    build_with(b"plain bytes, stored as they are".to_vec())
}

/// [`build`] with `plain` as the contents of `/plain.bin`.
fn build_with(plain: Vec<u8>) -> Vec<u8> {
    let mut b = vec![0u8; 0x20000];
    b[..8].copy_from_slice(b"REBUILD1");
    b[0x0C..0x10].copy_from_slice(b"TRBE");
    b[0x10..0x12].copy_from_slice(b"01");
    b[0x14] = 0; // 128 KiB
    put32(&mut b, 0x84, 0x4000);
    let mut at = 0x4000usize;
    let mut place = |b: &mut Vec<u8>, data: &[u8], align: usize, pad: u8| -> usize {
        at = at.next_multiple_of(align);
        let s = at;
        b[s..s + data.len()].copy_from_slice(data);
        at = s + data.len();
        let next = at.next_multiple_of(align);
        b[at..next].fill(pad);
        s
    };
    let arm9 = code(0x400, 3);
    let s = place(&mut b, &arm9, 0x200, 0xFF);
    put32(&mut b, 0x20, s as u32);
    put32(&mut b, 0x24, 0x0200_0800);
    put32(&mut b, 0x28, 0x0200_0000);
    put32(&mut b, 0x2C, arm9.len() as u32);
    let arm7 = code(0x200, 5);
    let s = place(&mut b, &arm7, 0x200, 0xFF);
    put32(&mut b, 0x30, s as u32);
    put32(&mut b, 0x34, 0x0238_0000);
    put32(&mut b, 0x38, 0x0238_0000);
    put32(&mut b, 0x3C, arm7.len() as u32);
    // FNT: root with two files, first file id 1 (id 0 is the overlay).
    let mut fnt = Vec::new();
    fnt.extend_from_slice(&8u32.to_le_bytes());
    fnt.extend_from_slice(&1u16.to_le_bytes());
    fnt.extend_from_slice(&1u16.to_le_bytes());
    for n in ["data.narc", "plain.bin"] {
        fnt.push(n.len() as u8);
        fnt.extend_from_slice(n.as_bytes());
    }
    fnt.push(0);
    let s = place(&mut b, &fnt, 0x200, 0xFF);
    put32(&mut b, 0x40, s as u32);
    put32(&mut b, 0x44, fnt.len() as u32);
    // Overlay 0 = file 0, backward-compressed with the shipped rules.
    let ov_plain = code(0x800, 11);
    let ov = backward::encode_with(&ov_plain, backward::EncodeRules::SHIPPED).unwrap();
    let rec = OverlayEntry {
        id: 0,
        ram_address: 0x0210_0000,
        ram_size: ov_plain.len() as u32,
        bss_size: 0x20,
        sinit_init: 0,
        sinit_init_end: 0,
        file_id: 0,
        compressed_size: ov.len() as u32,
        flag: overlay::OVERLAY_FLAG_COMPRESSED,
    };
    let ovt = overlay::table_to_bytes(&[rec]).unwrap();
    let s = place(&mut b, &ovt, 0x200, 0xFF);
    put32(&mut b, 0x50, s as u32);
    put32(&mut b, 0x54, ovt.len() as u32);
    let fat_at = place(&mut b, &[0u8; 24], 0x200, 0xFF);
    put32(&mut b, 0x48, fat_at as u32);
    put32(&mut b, 0x4C, 24);
    // Banner V1 with a valid checksum.
    let mut banner = vec![0u8; 0x840];
    banner[0] = 1;
    for (i, x) in banner[0x20..0x220].iter_mut().enumerate() {
        *x = (i % 16) as u8;
    }
    let crc = ndskit::banner::crc16(&banner[0x20..0x840]);
    banner[2..4].copy_from_slice(&crc.to_le_bytes());
    let s = place(&mut b, &banner, 0x200, 0xFF);
    put32(&mut b, 0x68, s as u32);
    // Files.
    let mut nb = NarcBuilder::new();
    nb.add("/a/one.bin", b"one one one one one one".repeat(20))
        .unwrap();
    nb.add("/two.bin", vec![7u8; 300]).unwrap();
    let narc = nb.build().unwrap().to_bytes().unwrap();
    let narc_lz = lz::encode(&narc, lz::Rules::ALL[0]).unwrap();
    let mut fat = Vec::new();
    for (data, pad) in [(&ov, 0xFF), (&narc_lz, 0xFF), (&plain, 0xFF)] {
        let s = place(&mut b, data, 0x200, pad);
        fat.extend_from_slice(&(s as u32).to_le_bytes());
        fat.extend_from_slice(&((s + data.len()) as u32).to_le_bytes());
    }
    b[fat_at..fat_at + 24].copy_from_slice(&fat);
    // A data gap after the files, then the application end and a zero tail.
    let s = place(&mut b, b"unmodelled gap data", 0x200, 0x00);
    put32(&mut b, 0x80, (s + 19) as u32);
    let logo = ndskit::banner::crc16(&b[0xC0..0x15C]);
    b[0x15C..0x15E].copy_from_slice(&logo.to_le_bytes());
    let crc = ndskit::rom::header_crc16(&b);
    b[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
    b
}

#[test]
fn synthetic_image_rebuilds_at_both_levels() {
    let image = build();
    ndskit::fs::FileSystem::parse(&image).unwrap();
    let dir = scratch("both");
    let stats = unpack_into(&image, &dir).unwrap();
    assert_eq!(stats["fallbacks"].as_array().map(Vec::len), Some(0));
    assert_eq!(stats["narc"], 1);
    assert_eq!(stats["compressed"], 2, "overlay and LZ77 layers");
    // The stored header has its derived fields zeroed.
    let m: Value =
        serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let derived = m["rom"]["regions"][0]["derived"].as_array().unwrap();
    for f in [
        "fat",
        "fnt",
        "ovt9",
        "header_crc",
        "rom_size",
        "banner_offset",
    ] {
        assert!(derived.contains(&json!(f)), "{f} derived");
    }
    let (l1, s1, _) = pack_from(&dir, Level::One, 1).unwrap();
    assert!(l1 == image, "level 1 byte-identical");
    assert_eq!(s1.inner_checks, 2);
    assert!(s1.inner_mismatches.is_empty());
    let (l2, s2, _) = pack_from(&dir, Level::Two, 1).unwrap();
    assert!(l2 == image, "level 2 byte-identical");
    assert_eq!(s2.methods["overlay-backward"].exact, 1);
    assert_eq!(s2.methods["lz10"].exact, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn level_two_relocates_a_grown_member() {
    let image = build();
    let dir = scratch("grow");
    unpack_into(&image, &dir).unwrap();
    // Swap the last file's part for a larger one, as an edit would.
    let path = dir.join("manifest.json");
    let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mut parts = Parts::create(&dir.join("parts")).unwrap();
    let big = vec![0x5Au8; 0x900];
    let sha = parts.put(&big).unwrap();
    for r in m["rom"]["regions"].as_array_mut().unwrap() {
        if r["kind"] == "file" && r["node"]["path"] == "/plain.bin" {
            r["node"] = json!({"kind": "leaf", "part": sha, "len": big.len(),
                "path": "/plain.bin", "name": "plain.bin"});
        }
    }
    std::fs::write(&path, serde_json::to_vec(&m).unwrap()).unwrap();
    let (l2, s2, _) = pack_from(&dir, Level::Two, 1).unwrap();
    let fs = ndskit::fs::FileSystem::parse(&l2).unwrap();
    assert_eq!(fs.data_by_path(&l2, "/plain.bin").unwrap(), big.as_slice());
    // The grown file kept its start; the gap data after it moved.
    assert_eq!(
        fs.lookup("/plain.bin").unwrap().start as usize,
        ndskit::fs::FileSystem::parse(&image)
            .unwrap()
            .lookup("/plain.bin")
            .unwrap()
            .start as usize
    );
    assert!(!s2.moved.is_empty());
    assert!(ndskit::rom::Header::parse(&l2).unwrap().header_crc16_ok);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn level_two_records_streams_carried_as_stored() {
    // A `1OZL` file whose stream is all literals: it decodes, but neither the shipped
    // parse nor LZO1X-1 makes it, so level 2 carries it as stored and records why.
    let data = b"abcabcabcabcabcabc".to_vec();
    let mut stream = vec![0x11 + data.len() as u8];
    stream.extend_from_slice(&data);
    stream.extend_from_slice(&[0x11, 0, 0]);
    let file = ndskit::engine_codec::lzo1::Lzo1File {
        decoded_size: data.len() as u32,
        stream,
    }
    .to_bytes();
    let image = build_with(file);
    let dir = scratch("carried");
    unpack_into(&image, &dir).unwrap();
    let (l2, s2, _) = pack_from(&dir, Level::Two, 1).unwrap();
    assert!(
        l2 == image,
        "level 2 byte-identical with the stream carried"
    );
    assert_eq!(s2.methods["1ozl"].not_encoded, 1);
    assert_eq!(s2.passed_through.len(), 1);
    let p = &s2.passed_through[0];
    assert_eq!(p["method"], "1ozl");
    assert_eq!(p["path"], "/plain.bin");
    assert_eq!(p["reason"], "no-policy-match");
    assert_eq!(s2.methods["lz10"].exact, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Unpack `image`, pack it at both levels and require both byte-identical; returns the
/// manifest.
fn round_trip(image: &[u8], tag: &str) -> Value {
    let dir = scratch(tag);
    unpack_into(image, &dir).unwrap();
    let m: Value =
        serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let (l1, _, _) = pack_from(&dir, Level::One, 1).unwrap();
    assert!(l1 == image, "{tag}: level 1 byte-identical");
    let (l2, _, _) = pack_from(&dir, Level::Two, 1).unwrap();
    assert!(l2 == image, "{tag}: level 2 byte-identical");
    let _ = std::fs::remove_dir_all(&dir);
    m
}

#[test]
fn image_whose_tables_do_not_parse_rebuilds_without_a_file_system() {
    // Erased-flash tables: every offset and size 0xFFFFFFFF.
    let mut image = build();
    for at in (0x40..0x60).step_by(4) {
        put32(&mut image, at, 0xFFFF_FFFF);
    }
    let crc = ndskit::rom::header_crc16(&image);
    image[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
    assert!(ndskit::fs::FileSystem::parse(&image).is_err());
    let m = round_trip(&image, "nofs");
    assert_eq!(m["rom"]["file_system"]["parsed"], false);
    let kinds: Vec<&str> = m["rom"]["regions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["kind"].as_str())
        .collect();
    assert!(kinds.contains(&"arm9") && kinds.contains(&"banner"));
    assert!(!kinds.contains(&"fat") && !kinds.contains(&"file"));
}

#[test]
fn module_right_after_the_header_is_not_a_header_extension() {
    // Move the ARM9 module to 0x200, right after the 0x200-byte header.
    let mut image = build();
    let h = ndskit::rom::Header::parse(&image).unwrap();
    let (s, n) = (h.arm9.rom_offset as usize, h.arm9.size as usize);
    let body = image[s..s + n].to_vec();
    image[s..s + n].fill(0xFF);
    image[0x200..0x200 + n].copy_from_slice(&body);
    put32(&mut image, 0x20, 0x200);
    let crc = ndskit::rom::header_crc16(&image);
    image[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
    let m = round_trip(&image, "hdr200");
    assert_eq!(m["rom"]["regions"][0]["len"], 0x200);
    assert_eq!(m["rom"]["regions"][0]["extended"], false);
}

#[test]
fn arm9_size_running_into_the_next_tables_is_cut_there() {
    // A header ARM9 size that covers the ARM7 module only in part.
    let mut image = build();
    let h = ndskit::rom::Header::parse(&image).unwrap();
    let a7 = h.arm7.rom_offset as usize;
    put32(
        &mut image,
        0x2C,
        (a7 + 0x10 - h.arm9.rom_offset as usize) as u32,
    );
    let crc = ndskit::rom::header_crc16(&image);
    image[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
    let m = round_trip(&image, "cut");
    let arm9 = m["rom"]["regions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "arm9")
        .unwrap();
    assert_eq!(
        arm9["offset"].as_u64().unwrap() + arm9["len"].as_u64().unwrap(),
        a7 as u64
    );
    assert!(arm9["cut_from"].as_u64().is_some());
}

#[test]
fn zero_tail_that_is_not_four_byte_padding_is_kept_as_layout() {
    use ndskit::compress::reproduce::Outcome;
    let data = b"tail tail tail tail tail".repeat(8);
    let mut stored = lz::encode(&data, lz::Rules::ALL[0]).unwrap();
    // Zero bytes that do not pad the stream to the next multiple of 4.
    let tail = if stored.len() % 4 == 3 { 2 } else { 1 };
    stored.resize(stored.len() + tail, 0);
    match pack::reproduce("lz10", &data, &stored, tail) {
        Outcome::Exact { bytes, variant } => {
            assert_eq!(bytes, stored);
            assert!(variant.ends_with(&format!("zero tail {tail}")), "{variant}");
        }
        o => panic!("{o:?}"),
    }
}
