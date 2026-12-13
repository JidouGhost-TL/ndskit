//! Synthetic-fixture test for `ndskit::code::unpack_code`: duplicate overlay ids within one
//! table (two groups that each restart at 0, as seen on B6O*/BM8* titles whose ARM9 overlay
//! table holds two id-restarting groups) must not collide on disk. Every overlay image is
//! named by its FAT file id, which never repeats within a table, not by its overlay `id`,
//! which can (decisions.md "Pending overlay modules (18 in 5 titles: B6O*, BM8*)").

use std::collections::BTreeSet;

use ndskit::code::unpack_code;
use ndskit::rom::header_crc16;

const IMAGE_LEN: usize = 0x1800;
const ARM9_OFF: usize = 0x1000;
const ARM7_OFF: usize = 0x1100;
const FAT_OFF: usize = 0x1200;
const OVT9_OFF: usize = 0x1300;
const FILES_OFF: usize = 0x1400;

fn put32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

/// One 32-byte ARM9 overlay-table record (`FSOverlayInfoHeader`). `id` is the record's own
/// overlay id (may repeat across two groups in one table); `file_id` is the FAT id that
/// actually locates the image (never repeats).
fn overlay_record(id: u32, file_id: u32) -> [u8; 32] {
    let mut r = [0u8; 32];
    for (i, w) in [id, 0x0210_0000 + id * 0x1000, 0x20u32, 0u32, 0u32, 0u32, file_id]
        .into_iter()
        .enumerate()
    {
        r[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    // word 7: compressed_size(24) | flag(8) = 0 => uncompressed.
    r
}

/// A minimal cartridge image: no FNT, no ARM7 overlays, and an ARM9 overlay table with two
/// id-restarting groups (ids 0,1,0,1) over four distinct FAT file ids (0..=3), each holding
/// distinct bytes so a naming collision is observable (the overwritten file would read back
/// the wrong content).
fn fixture() -> (Vec<u8>, [Vec<u8>; 4]) {
    let mut b = vec![0u8; IMAGE_LEN];
    b[0x0C..0x10].copy_from_slice(b"ATST");
    b[0x10..0x12].copy_from_slice(b"01");

    b[ARM9_OFF..ARM9_OFF + 0x80].fill(0x11);
    put32(&mut b, 0x20, ARM9_OFF as u32);
    put32(&mut b, 0x24, 0x0200_0800);
    put32(&mut b, 0x28, 0x0200_0000);
    put32(&mut b, 0x2C, 0x80);

    b[ARM7_OFF..ARM7_OFF + 0x40].fill(0x22);
    put32(&mut b, 0x30, ARM7_OFF as u32);
    put32(&mut b, 0x34, 0x0238_0000);
    put32(&mut b, 0x38, 0x0238_0000);
    put32(&mut b, 0x3C, 0x40);

    // FNT absent: a zero-length table parses as an empty tree.
    put32(&mut b, 0x40, 0);
    put32(&mut b, 0x44, 0);

    // Four FAT entries (the overlay file ids), each a distinct 0x20-byte block.
    let contents: [Vec<u8>; 4] = std::array::from_fn(|i| vec![0xA0u8.wrapping_add(i as u8); 0x20]);
    let mut fat = Vec::new();
    for (i, c) in contents.iter().enumerate() {
        let start = FILES_OFF + i * 0x20;
        b[start..start + c.len()].copy_from_slice(c);
        fat.extend_from_slice(&(start as u32).to_le_bytes());
        fat.extend_from_slice(&((start + c.len()) as u32).to_le_bytes());
    }
    b[FAT_OFF..FAT_OFF + fat.len()].copy_from_slice(&fat);
    put32(&mut b, 0x48, FAT_OFF as u32);
    put32(&mut b, 0x4C, fat.len() as u32);

    // ARM9 overlay table: two groups, each restarting ids 0 and 1, over file ids 0..=3.
    let mut ovt9 = Vec::new();
    for (id, file_id) in [(0u32, 0u32), (1, 1), (0, 2), (1, 3)] {
        ovt9.extend_from_slice(&overlay_record(id, file_id));
    }
    b[OVT9_OFF..OVT9_OFF + ovt9.len()].copy_from_slice(&ovt9);
    put32(&mut b, 0x50, OVT9_OFF as u32);
    put32(&mut b, 0x54, ovt9.len() as u32);
    // ARM7 overlay table: absent.
    put32(&mut b, 0x58, 0);
    put32(&mut b, 0x5C, 0);

    put32(&mut b, 0x68, 0); // no banner
    put32(&mut b, 0x80, (FILES_OFF + contents.len() * 0x20) as u32);
    put32(&mut b, 0x84, 0x4000);

    let crc = header_crc16(&b);
    b[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
    (b, contents)
}

fn scratch_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ndskit-unpack-code-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn duplicate_overlay_ids_get_distinct_paths_by_file_id() {
    let (image, contents) = fixture();
    let rom_dir = scratch_dir("rom");
    std::fs::create_dir_all(&rom_dir).unwrap();
    let rom_path = rom_dir.join("test.nds");
    std::fs::write(&rom_path, &image).unwrap();
    let out_dir = scratch_dir("out");

    let report = unpack_code(rom_path.to_str().unwrap(), out_dir.to_str().unwrap()).unwrap();
    assert!(report.failure.is_none(), "unexpected failure: {:?}", report.failure);

    let code: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.join("code.json")).unwrap()).unwrap();
    let overlays = code["overlays"].as_array().unwrap();
    assert_eq!(overlays.len(), 4);

    // Every overlay got its own path: 4 distinct paths, not 2. Naming by the (repeating)
    // overlay id would collide the two id-0 and the two id-1 entries, so the second write of
    // each pair would silently overwrite the first on disk.
    let paths: BTreeSet<&str> = overlays.iter().map(|o| o["path"].as_str().unwrap()).collect();
    assert_eq!(paths.len(), 4, "overlay paths collided: {paths:?}");

    // Each overlay's file holds its own file id's bytes, never a sibling's.
    for o in overlays {
        let file_id = o["file_id"].as_u64().unwrap() as usize;
        let path = o["path"].as_str().unwrap();
        let got = std::fs::read(out_dir.join(path)).unwrap();
        assert_eq!(got, contents[file_id], "overlay file_id {file_id} path {path}");
    }

    let _ = std::fs::remove_dir_all(&rom_dir);
    let _ = std::fs::remove_dir_all(&out_dir);
}
