//! Synthetic-fixture tests: a small hand-built image with a 2-level name tree, ARM9 and
//! ARM7 overlays, an unreferenced FAT id, and padded gaps. No ROM bytes are involved.

use std::path::PathBuf;

use nds_fs::overlay::{self, OVERLAY_FLAG_COMPRESSED};
use nds_fs::{
    Decompressor, FileInfo, FileKind, FileSystem, FsError, NoDecompression, OverlayEntry,
    Processor, Repacker, TreeNodeKind,
};

const PAD: u8 = 0xFF;
const ARM9_OFF: usize = 0x4000;
const ARM7_OFF: usize = 0x4200;
const FNT_OFF: usize = 0x4400;
const OVT9_OFF: usize = 0x4600;
const OVT7_OFF: usize = 0x4700;
const FAT_OFF: usize = 0x4800;
const BANNER_OFF: usize = 0x4A00;
const FILES_OFF: usize = 0x5400;
const IMAGE_LEN: usize = 0x8000;

fn put32(b: &mut [u8], off: usize, v: u32) {
    b[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

fn file_name_entry(out: &mut Vec<u8>, name: &str) {
    out.push(name.len() as u8);
    out.extend_from_slice(name.as_bytes());
}

fn dir_name_entry(out: &mut Vec<u8>, name: &str, id: u16) {
    out.push(0x80 | name.len() as u8);
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&id.to_le_bytes());
}

/// Hand-encoded FNT: `/readme.txt`, `/data/a.bin`, `/data/sub/b.bin`, `/data/sub/c.bin`.
/// `dot_dot` renames `c.bin` to `..` (legal to parse, unsafe to extract).
fn fnt_bytes(dot_dot: bool) -> Vec<u8> {
    let mut root = Vec::new();
    file_name_entry(&mut root, "readme.txt");
    dir_name_entry(&mut root, "data", 0xF001);
    root.push(0);
    let mut data = Vec::new();
    file_name_entry(&mut data, "a.bin");
    dir_name_entry(&mut data, "sub", 0xF002);
    data.push(0);
    let mut sub = Vec::new();
    file_name_entry(&mut sub, "b.bin");
    file_name_entry(&mut sub, if dot_dot { ".." } else { "c.bin" });
    sub.push(0);
    let base = 3 * 8;
    let mut t = Vec::new();
    for (start, first, parent) in [
        (base, 3u16, 3u16),
        (base + root.len(), 4, 0xF000),
        (base + root.len() + data.len(), 5, 0xF001),
    ] {
        t.extend_from_slice(&(start as u32).to_le_bytes());
        t.extend_from_slice(&first.to_le_bytes());
        t.extend_from_slice(&parent.to_le_bytes());
    }
    t.extend(root);
    t.extend(data);
    t.extend(sub);
    t
}

fn file_contents() -> Vec<Vec<u8>> {
    let sizes = [0x300usize, 0x120, 0x80, 0x40, 0x1F0, 0x10, 0x101];
    sizes
        .iter()
        .enumerate()
        .map(|(i, &n)| (0..n).map(|j| (i * 31 + j * 7) as u8 | 1).collect())
        .collect()
}

struct Fixture {
    image: Vec<u8>,
    /// FAT extents of ids 0..=6 (id 7 is `{0, 0}`).
    extents: Vec<(usize, usize)>,
}

fn build(dot_dot: bool, unit_code: u8) -> Fixture {
    let mut b = vec![PAD; IMAGE_LEN];
    b[..0x4000].fill(0);
    b[..6].copy_from_slice(b"NDSFS1");
    b[0x0C..0x10].copy_from_slice(b"TFSE");
    b[0x10..0x12].copy_from_slice(b"01");
    b[0x12] = unit_code;
    b[0x14] = 0; // 128 KiB capacity
    let fnt = fnt_bytes(dot_dot);
    // Static modules, with non-padding "footer" bytes after ARM9.
    b[ARM9_OFF..ARM9_OFF + 0x100].fill(0x99);
    b[ARM9_OFF + 0x100..ARM9_OFF + 0x10C].fill(0x21);
    b[ARM9_OFF + 0x10C..ARM7_OFF].fill(0);
    b[ARM7_OFF..ARM7_OFF + 0x80].fill(0x77);
    put32(&mut b, 0x20, ARM9_OFF as u32);
    put32(&mut b, 0x24, 0x0200_0800);
    put32(&mut b, 0x28, 0x0200_0000);
    put32(&mut b, 0x2C, 0x100);
    put32(&mut b, 0x30, ARM7_OFF as u32);
    put32(&mut b, 0x34, 0x0238_0000);
    put32(&mut b, 0x38, 0x0238_0000);
    put32(&mut b, 0x3C, 0x80);
    b[FNT_OFF..FNT_OFF + fnt.len()].copy_from_slice(&fnt);
    put32(&mut b, 0x40, FNT_OFF as u32);
    put32(&mut b, 0x44, fnt.len() as u32);

    // Files, each 512-aligned, PAD between.
    let files = file_contents();
    let mut extents = Vec::new();
    let mut pos = FILES_OFF;
    for f in &files {
        b[pos..pos + f.len()].copy_from_slice(f);
        extents.push((pos, pos + f.len()));
        pos = (pos + f.len()).next_multiple_of(0x200);
    }
    let mut fat = Vec::new();
    for &(s, e) in &extents {
        fat.extend_from_slice(&(s as u32).to_le_bytes());
        fat.extend_from_slice(&(e as u32).to_le_bytes());
    }
    fat.extend_from_slice(&[0; 8]); // id 7 unused
    b[FAT_OFF..FAT_OFF + fat.len()].copy_from_slice(&fat);
    put32(&mut b, 0x48, FAT_OFF as u32);
    put32(&mut b, 0x4C, fat.len() as u32);

    // Overlays: ARM9 #0 -> id 0, ARM9 #1 -> id 1 (compressed), ARM7 #0 -> id 2.
    let ov = |id: u32, file_id: u32, flag: u8, comp: u32| {
        let mut r = Vec::new();
        for w in [
            id,
            0x0210_0000,
            0x400,
            0x20,
            0x0210_0100,
            0x0210_0104,
            file_id,
        ] {
            r.extend_from_slice(&w.to_le_bytes());
        }
        r.extend_from_slice(&(comp | (u32::from(flag) << 24)).to_le_bytes());
        r
    };
    let mut ovt9 = ov(0, 0, 0, 0);
    ovt9.extend(ov(1, 1, OVERLAY_FLAG_COMPRESSED, 0x120));
    let ovt7 = ov(0, 2, 0, 0);
    b[OVT9_OFF..OVT9_OFF + 64].copy_from_slice(&ovt9);
    b[OVT7_OFF..OVT7_OFF + 32].copy_from_slice(&ovt7);
    put32(&mut b, 0x50, OVT9_OFF as u32);
    put32(&mut b, 0x54, 64);
    put32(&mut b, 0x58, OVT7_OFF as u32);
    put32(&mut b, 0x5C, 32);
    b[BANNER_OFF] = 1;
    b[BANNER_OFF + 1..BANNER_OFF + 0x840].fill(0x42);
    put32(&mut b, 0x68, BANNER_OFF as u32);
    put32(&mut b, 0x80, extents.last().unwrap().1 as u32);
    put32(&mut b, 0x84, 0x4000);
    let crc = nds_rom::header_crc16(&b);
    b[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
    Fixture { image: b, extents }
}

fn fixture() -> Fixture {
    build(false, 0)
}

fn scratch_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nds-fs-test-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn walks_tree_overlays_and_unreferenced_ids() {
    let fx = fixture();
    let fs = FileSystem::parse(&fx.image).unwrap();
    let files = fs.files();
    assert_eq!(files.len(), 8);
    let paths: Vec<_> = files.iter().map(FileInfo::display_path).collect();
    assert_eq!(
        paths,
        [
            "<overlay9 #0>",
            "<overlay9 #1>",
            "<overlay7 #0>",
            "/readme.txt",
            "/data/a.bin",
            "/data/sub/b.bin",
            "/data/sub/c.bin",
            "<file 7>",
        ]
    );
    for (f, &(s, e)) in files.iter().zip(&fx.extents) {
        assert_eq!((f.start as usize, f.end as usize), (s, e));
    }
    assert_eq!(
        files[1].kind,
        FileKind::Overlay {
            processor: Processor::Arm9,
            index: 1
        }
    );
    assert!(files[2].is_overlay() && !files[3].is_overlay());
    assert_eq!(files[7].kind, FileKind::Unreferenced);
    assert!(files[7].is_empty());

    let ov = &fs.overlays(Processor::Arm9)[1];
    assert_eq!(
        *ov,
        OverlayEntry {
            id: 1,
            ram_address: 0x0210_0000,
            ram_size: 0x400,
            bss_size: 0x20,
            sinit_init: 0x0210_0100,
            sinit_init_end: 0x0210_0104,
            file_id: 1,
            compressed_size: 0x120,
            flag: OVERLAY_FLAG_COMPRESSED,
        }
    );
    assert!(ov.is_compressed() && !ov.is_authenticated());
    assert!(!fs.overlays(Processor::Arm7)[0].is_compressed());

    let dirs: Vec<_> = fs
        .dirs()
        .iter()
        .map(|d| (d.path.as_str(), d.depth))
        .collect();
    assert_eq!(dirs, [("/", 0), ("/data", 1), ("/data/sub", 2)]);

    let want = file_contents();
    assert_eq!(
        fs.data_by_path(&fx.image, "/data/sub/b.bin").unwrap(),
        want[5]
    );
    assert_eq!(fs.data_by_path(&fx.image, "data/a.bin").unwrap(), want[4]);
    assert_eq!(fs.data(&fx.image, 0).unwrap(), want[0]);
    assert!(
        fs.lookup("/DATA/a.bin").is_none(),
        "lookups are case-sensitive"
    );
    assert!(matches!(
        fs.data(&fx.image, 99),
        Err(FsError::NoSuchFile(99))
    ));
}

#[test]
fn tree_is_depth_first_in_stored_order() {
    let fx = fixture();
    let fs = FileSystem::parse(&fx.image).unwrap();
    let tree: Vec<_> = fs
        .tree()
        .into_iter()
        .map(|n| (n.depth, n.name, n.kind))
        .collect();
    assert_eq!(
        tree,
        [
            (1, "readme.txt".into(), TreeNodeKind::File(3)),
            (1, "data".into(), TreeNodeKind::Dir(0xF001)),
            (2, "a.bin".into(), TreeNodeKind::File(4)),
            (2, "sub".into(), TreeNodeKind::Dir(0xF002)),
            (3, "b.bin".into(), TreeNodeKind::File(5)),
            (3, "c.bin".into(), TreeNodeKind::File(6)),
        ]
    );
}

#[test]
fn tables_reserialize_byte_identically() {
    let fx = fixture();
    let fs = FileSystem::parse(&fx.image).unwrap();
    let fnt = fnt_bytes(false);
    assert!(fs.fnt.is_canonical());
    assert_eq!(fs.fnt.to_bytes().unwrap(), fnt);
    let fat_len = fs.fat.len() * 8;
    assert_eq!(fs.fat.to_bytes(), fx.image[FAT_OFF..FAT_OFF + fat_len]);
    assert_eq!(
        overlay::table_to_bytes(&fs.arm9_overlays).unwrap(),
        fx.image[OVT9_OFF..OVT9_OFF + 64]
    );
    assert_eq!(
        overlay::table_to_bytes(&fs.arm7_overlays).unwrap(),
        fx.image[OVT7_OFF..OVT7_OFF + 32]
    );
}

#[test]
fn unmodified_repack_is_byte_identical() {
    let fx = fixture();
    let out = Repacker::new(&fx.image).unwrap().build().unwrap();
    assert_eq!(out.image, fx.image);
    assert!(out.in_place.is_empty() && out.relocated.is_empty());

    // Supplying every file with its own content is also a no-op.
    let fs = FileSystem::parse(&fx.image).unwrap();
    let mut r = Repacker::new(&fx.image).unwrap();
    for f in fs.files() {
        r.replace(f.id, fs.data(&fx.image, f.id).unwrap().to_vec())
            .unwrap();
    }
    assert_eq!(r.build().unwrap().image, fx.image);
}

#[test]
fn rebuild_from_files_into_blanked_template_restores_original() {
    let fx = fixture();
    let fs = FileSystem::parse(&fx.image).unwrap();
    let mut blank = fx.image.clone();
    for &(s, e) in &fx.extents {
        blank[s..e].fill(PAD);
    }
    let mut r = Repacker::new(&blank).unwrap();
    for f in fs.files() {
        r.replace(f.id, fs.data(&fx.image, f.id).unwrap().to_vec())
            .unwrap();
    }
    let out = r.build().unwrap();
    assert_eq!(out.image, fx.image);
    assert_eq!(out.in_place.len(), 7);
}

#[test]
fn shrunk_file_stays_in_place_and_pads() {
    let fx = fixture();
    let mut r = Repacker::new(&fx.image).unwrap();
    r.replace_path("/data/a.bin", vec![0xAB; 0x10]).unwrap();
    let out = r.build().unwrap();
    assert_eq!(out.in_place, [4]);
    let fs = FileSystem::parse(&out.image).unwrap();
    let f = fs.lookup("/data/a.bin").unwrap();
    assert_eq!(f.start as usize, fx.extents[4].0);
    assert_eq!(f.len(), 0x10);
    let (s, e) = fx.extents[4];
    assert!(out.image[s + 0x10..e].iter().all(|&b| b == PAD));
    // Header untouched (no growth), so the CRC is unchanged.
    assert_eq!(out.image[..0x160], fx.image[..0x160]);
    for id in [0u16, 1, 2, 3, 5, 6] {
        assert_eq!(
            fs.data(&out.image, id).unwrap(),
            FileSystem::parse(&fx.image)
                .unwrap()
                .data(&fx.image, id)
                .unwrap()
        );
    }
}

#[test]
fn grown_file_uses_padding_slack_in_place() {
    let fx = fixture();
    let (s, _) = fx.extents[3]; // readme: 0x40 bytes in a 0x200 slot
    let mut r = Repacker::new(&fx.image).unwrap();
    r.replace(3, vec![0x5A; 0x200]).unwrap();
    let out = r.build().unwrap();
    assert_eq!(out.in_place, [3]);
    let fs = FileSystem::parse(&out.image).unwrap();
    assert_eq!(fs.file(3).unwrap().start as usize, s);
    assert_eq!(fs.data(&out.image, 3).unwrap(), vec![0x5A; 0x200]);
    assert_eq!(fs.file(4).unwrap().start as usize, fx.extents[4].0);
}

#[test]
fn oversized_file_is_relocated_to_aligned_end() {
    let fx = fixture();
    let mut r = Repacker::new(&fx.image).unwrap();
    let big = vec![0xC3; 0x500];
    r.replace(4, big.clone()).unwrap();
    let out = r.build().unwrap();
    assert_eq!(out.relocated, [4]);
    let h = nds_rom::Header::parse(&out.image).unwrap();
    assert!(h.header_crc16_ok, "header CRC recomputed");
    let fs = FileSystem::parse(&out.image).unwrap();
    let f = fs.file(4).unwrap();
    let old_last_end = fx.extents[6].1;
    assert_eq!(f.start as usize, old_last_end.next_multiple_of(512));
    assert_eq!(fs.data(&out.image, 4).unwrap(), big);
    assert_eq!(h.total_used_rom_size, f.end);
    let (s, e) = fx.extents[4];
    assert!(
        out.image[s..e].iter().all(|&b| b == PAD),
        "old extent vacated"
    );
    // Nothing else moved.
    for id in [0u16, 1, 2, 3, 5, 6] {
        let g = fs.file(id).unwrap();
        assert_eq!((g.start as usize, g.end as usize), fx.extents[id as usize]);
    }
    assert_eq!(out.image.len(), IMAGE_LEN);
}

#[test]
fn last_file_grows_past_trimmed_image_end() {
    let fx = fixture();
    let mut r = Repacker::new(&fx.image).unwrap();
    let big = vec![0x11; 0x4000];
    r.replace(6, big.clone()).unwrap();
    let out = r.build().unwrap();
    assert_eq!(out.in_place, [6]);
    assert_eq!(out.image.len(), fx.extents[6].0 + 0x4000);
    let fs = FileSystem::parse(&out.image).unwrap();
    assert_eq!(fs.data(&out.image, 6).unwrap(), big);
}

#[test]
fn unused_id_and_capacity_limits() {
    let fx = fixture();
    let mut r = Repacker::new(&fx.image).unwrap();
    r.replace(7, b"new file".to_vec()).unwrap();
    let out = r.build().unwrap();
    assert_eq!(out.relocated, [7]);
    let fs = FileSystem::parse(&out.image).unwrap();
    assert_eq!(fs.data(&out.image, 7).unwrap(), b"new file");

    let mut r = Repacker::new(&fx.image).unwrap();
    r.replace(4, vec![0; 0x20000]).unwrap();
    assert!(matches!(r.build(), Err(FsError::Repack(_))));
    assert!(matches!(
        Repacker::new(&fx.image).unwrap().replace(8, vec![]),
        Err(FsError::NoSuchFile(8))
    ));
}

#[test]
fn twl_images_refuse_relocation_but_allow_in_place() {
    let fx = build(false, 0x02);
    let mut r = Repacker::new(&fx.image).unwrap();
    r.replace(4, vec![1; 0x10]).unwrap();
    assert!(r.build().is_ok());
    r.replace(4, vec![1; 0x800]).unwrap();
    assert!(matches!(r.build(), Err(FsError::Repack(_))));
}

#[test]
fn overlay_records_are_editable_and_round_trip() {
    let fx = fixture();
    let mut r = Repacker::new(&fx.image).unwrap();
    r.replace(1, vec![0xEE; 0x100]).unwrap();
    let rec = r.overlay_mut(Processor::Arm9, 1).unwrap();
    rec.compressed_size = 0x100;
    let out = r.build().unwrap();
    let fs = FileSystem::parse(&out.image).unwrap();
    assert_eq!(fs.overlays(Processor::Arm9)[1].compressed_size, 0x100);
    assert!(fs.overlays(Processor::Arm9)[1].is_compressed());

    let mut r = Repacker::new(&fx.image).unwrap();
    r.overlay_mut(Processor::Arm7, 0).unwrap().compressed_size = 0x0100_0000;
    assert!(r.build().is_err(), "compressed size must fit 24 bits");
}

struct Fake;
impl Decompressor for Fake {
    fn decompress_overlay(&self, e: &OverlayEntry, stored: &[u8]) -> Result<Vec<u8>, FsError> {
        let mut v = stored.to_vec();
        v.resize(e.ram_size as usize, 0);
        Ok(v)
    }
}

#[test]
fn decompression_hook_routes_compressed_overlays() {
    let fx = fixture();
    let fs = FileSystem::parse(&fx.image).unwrap();
    assert!(matches!(
        fs.decoded(&fx.image, 1, &NoDecompression),
        Err(FsError::Decompress(_))
    ));
    assert_eq!(fs.decoded(&fx.image, 1, &Fake).unwrap().len(), 0x400);
    // Uncompressed overlay and named files pass through as stored.
    assert_eq!(
        fs.decoded(&fx.image, 0, &NoDecompression).unwrap().as_ref(),
        fs.data(&fx.image, 0).unwrap()
    );
    assert_eq!(
        fs.decoded(&fx.image, 3, &NoDecompression).unwrap().as_ref(),
        fs.data(&fx.image, 3).unwrap()
    );
}

#[test]
fn extracts_all_and_subtrees() {
    let fx = fixture();
    let fs = FileSystem::parse(&fx.image).unwrap();
    let dir = scratch_dir("all");
    assert_eq!(fs.extract(&fx.image, &dir).unwrap(), 7);
    let want = file_contents();
    assert_eq!(
        std::fs::read(dir.join("files/data/sub/c.bin")).unwrap(),
        want[6]
    );
    assert_eq!(
        std::fs::read(dir.join("overlay9/overlay9_0001.bin")).unwrap(),
        want[1]
    );
    assert_eq!(
        std::fs::read(dir.join("overlay7/overlay7_0000.bin")).unwrap(),
        want[2]
    );
    assert!(
        !dir.join("unreferenced").exists(),
        "{{0,0}} ids are skipped"
    );

    let sub = scratch_dir("sub");
    assert_eq!(fs.extract_subtree(&fx.image, "/data", &sub).unwrap(), 3);
    assert_eq!(std::fs::read(sub.join("data/sub/b.bin")).unwrap(), want[5]);
    let one = scratch_dir("one");
    assert_eq!(
        fs.extract_subtree(&fx.image, "/data/a.bin", &one).unwrap(),
        1
    );
    assert_eq!(std::fs::read(one.join("a.bin")).unwrap(), want[4]);
    assert!(matches!(
        fs.extract_subtree(&fx.image, "/nope", &one),
        Err(FsError::NoSuchPath(_))
    ));
    for d in [dir, sub, one] {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[test]
fn unsafe_names_parse_but_do_not_extract() {
    let fx = build(true, 0);
    let fs = FileSystem::parse(&fx.image).unwrap();
    assert_eq!(fs.file(6).unwrap().path.as_deref(), Some("/data/sub/.."));
    let dir = scratch_dir("unsafe");
    assert!(matches!(
        fs.extract(&fx.image, &dir),
        Err(FsError::UnsafeName(_))
    ));
    let _ = std::fs::remove_dir_all(dir);
}

fn patched(f: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut b = fixture().image;
    f(&mut b);
    b
}

#[test]
fn malformed_tables_are_errors() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("truncated header", fixture().image[..0x100].to_vec()),
        ("FAT past image", patched(|b| put32(b, 0x4C, 0x10_0000))),
        ("FAT not multiple of 8", patched(|b| put32(b, 0x4C, 63))),
        (
            "FAT entry past image",
            patched(|b| put32(b, FAT_OFF + 4, IMAGE_LEN as u32 + 1)),
        ),
        (
            "FAT entry reversed",
            patched(|b| put32(b, FAT_OFF, FILES_OFF as u32 + 0x400)),
        ),
        (
            "FNT zero dirs",
            patched(|b| b[FNT_OFF + 6..FNT_OFF + 8].fill(0)),
        ),
        ("FNT dirs overflow table", patched(|b| b[FNT_OFF + 6] = 200)),
        (
            "FNT entry_start outside",
            patched(|b| put32(b, FNT_OFF, 0x7000)),
        ),
        (
            "FNT child out of range",
            patched(|b| {
                // root's "data" dir id low byte: after 1+10 ("readme.txt") + 1+4 ("data")
                let at = FNT_OFF + 24 + 11 + 5;
                b[at + 1] = 0xF7;
            }),
        ),
        (
            "FNT parent mismatch",
            patched(|b| b[FNT_OFF + 16 + 6] = 0x00),
        ),
        ("FNT file id past FAT", patched(|b| b[FNT_OFF + 4] = 0x40)),
        (
            "FNT missing terminator",
            patched(|b| {
                let len = u32::from_le_bytes(b[0x44..0x48].try_into().unwrap());
                put32(b, 0x44, len - 1);
            }),
        ),
        ("overlay table size", patched(|b| put32(b, 0x54, 40))),
        (
            "overlay file id past FAT",
            patched(|b| put32(b, OVT9_OFF + 24, 50)),
        ),
        (
            "overlay claims named file",
            patched(|b| put32(b, OVT9_OFF + 24, 3)),
        ),
    ];
    for (what, image) in cases {
        assert!(FileSystem::parse(&image).is_err(), "{what} should fail");
    }
}

#[test]
fn arbitrary_corruption_never_panics() {
    let base = fixture().image;
    // Flip every byte of the header table fields and the FNT/FAT/OVT blocks.
    let regions = [
        0x40..0x60,
        FNT_OFF..FNT_OFF + 0x60,
        OVT9_OFF..OVT9_OFF + 0x60,
        FAT_OFF..FAT_OFF + 0x40,
    ];
    for r in regions {
        for i in r {
            for v in [0x00, 0x7F, 0x80, 0xFF] {
                let mut b = base.clone();
                b[i] = v;
                if let Ok(fs) = FileSystem::parse(&b) {
                    for f in fs.files() {
                        let _ = fs.data(&b, f.id).unwrap();
                    }
                    let _ = fs.tree();
                    let _ = Repacker::new(&b).unwrap().build();
                }
            }
        }
    }
    for len in (0..base.len()).step_by(0x101) {
        let _ = FileSystem::parse(&base[..len]);
    }
}
