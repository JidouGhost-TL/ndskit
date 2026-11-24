//! Synthetic fixtures: build, parse, list, extract, repack.

use nds_narc::*;

fn sample() -> Narc {
    // The three-file example from the Archive Format manual (§5.2).
    let mut b = NarcBuilder::new();
    b.add("sprite.bin", vec![1; 5]).unwrap();
    b.add("screen.bin", vec![2; 8]).unwrap();
    b.add("model/player.nmd", vec![3; 3]).unwrap();
    b.build().unwrap()
}

#[test]
fn manual_example_layout() {
    let n = sample();
    let bytes = n.to_bytes().unwrap();
    assert_eq!(&bytes[..4], b"NARC");
    assert_eq!(
        &bytes[4..6],
        &[0xFE, 0xFF],
        "byte-order mark as shipped archives store it"
    );
    assert_eq!(u16::from_le_bytes([bytes[6], bytes[7]]), 0x0100);
    assert_eq!(
        u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize,
        bytes.len()
    );
    assert_eq!(&bytes[16..20], b"BTAF");
    assert_eq!(n.len(), 3);
    assert_eq!(n.path(0), Some("/sprite.bin"));
    assert_eq!(n.path(1), Some("/screen.bin"));
    assert_eq!(n.path(2), Some("/model/player.nmd"));
    assert_eq!(n.dirs().len(), 2);
    assert_eq!(n.fnt.dirs[0].parent, 2, "root records the directory count");
    assert_eq!(n.fnt.dirs[1].parent, 0xF000);
    assert_eq!(n.fnt.dirs[1].first_file_id, 2);
    assert_eq!(n.lookup("model/player.nmd").unwrap().data, &[3, 3, 3]);
    // Files are 4-byte aligned with 0xFF padding; the first file image is aligned too.
    let off = n.image_offset().unwrap();
    assert_eq!(off % 4, 0);
    assert_eq!(n.fat.entries[1].start, 8);
    assert_eq!(&n.image[5..8], &[0xFF; 3]);
    assert_eq!(n.fat.entries[2].start, 16);
    assert_eq!(n.detect_layout(), Some(Layout::default()));
}

#[test]
fn parse_round_trip() {
    let n = sample();
    let bytes = n.to_bytes().unwrap();
    let p = Narc::parse(&bytes).unwrap();
    assert_eq!(p, n);
    assert_eq!(p.to_bytes().unwrap(), bytes);
    // Bytes after fileSize are kept.
    let mut t = bytes.clone();
    t.extend_from_slice(&[0, 0, 0]);
    let p = Narc::parse(&t).unwrap();
    assert_eq!(p.trailing, [0, 0, 0]);
    assert_eq!(p.to_bytes().unwrap(), t);
}

#[test]
fn alignments_and_unnamed() {
    for a in ALIGNMENTS {
        let mut b = NarcBuilder::without_names().alignment(a);
        for i in 0..5u8 {
            b.add("", vec![i; 1 + i as usize * 3]).unwrap();
        }
        let n = b.build().unwrap();
        assert!(!n.has_names());
        assert_eq!(n.len(), 5);
        assert_eq!(n.image_offset().unwrap() % a, 0);
        for e in &n.fat.entries {
            assert_eq!(e.start as usize % a, 0);
        }
        assert_eq!(n.file(4).unwrap(), &[4; 13]);
        assert_eq!(n.detect_layout().unwrap().alignment, a);
        let bytes = n.to_bytes().unwrap();
        assert_eq!(Narc::parse(&bytes).unwrap().to_bytes().unwrap(), bytes);
    }
    assert!(NarcBuilder::new().alignment(2).build().is_err());
}

#[test]
fn repack_identity_and_replace() {
    let n = sample();
    let bytes = n.to_bytes().unwrap();
    assert_eq!(
        Repacker::new(&n).build().unwrap().to_bytes().unwrap(),
        bytes
    );
    let mut r = Repacker::new(&n);
    r.replace_path("/sprite.bin", vec![9; 11]).unwrap();
    let m = r.build().unwrap();
    assert_eq!(m.file(0).unwrap(), &[9; 11]);
    assert_eq!(m.file(1).unwrap(), &[2; 8]);
    assert_eq!(m.fat.entries[1].start, 12);
    assert_eq!(m.path(2), Some("/model/player.nmd"));
    assert!(Repacker::new(&n).replace(3, vec![]).is_err());
    assert!(Repacker::new(&n).replace_path("/nope", vec![]).is_err());
}

#[test]
fn builder_numbering_and_sorting() {
    let mut b = NarcBuilder::new().sorted(true);
    b.add("b/x", vec![1]).unwrap();
    b.add("z", vec![2]).unwrap();
    b.add("a", vec![3]).unwrap();
    b.add("b/c/y", vec![4]).unwrap();
    let n = b.build().unwrap();
    // Root files first (sorted), then b's, then b/c's.
    let paths: Vec<_> = (0..4).map(|i| n.path(i).unwrap().to_string()).collect();
    assert_eq!(paths, ["/a", "/z", "/b/x", "/b/c/y"]);
    assert_eq!(n.dirs().len(), 3);
    let mut b = NarcBuilder::new();
    b.add("a", vec![]).unwrap();
    assert!(b.add("a", vec![]).is_err());
    assert!(b.add("a/b", vec![]).is_err());
    assert!(b.add("../x", vec![]).is_err());
}

#[test]
fn extract_writes_tree() {
    let n = sample();
    let dir = std::env::temp_dir().join(format!("nds-narc-test-{}", std::process::id()));
    assert_eq!(n.extract(&dir).unwrap(), 3);
    assert_eq!(
        std::fs::read(dir.join("model/player.nmd")).unwrap(),
        [3, 3, 3]
    );
    std::fs::remove_dir_all(&dir).unwrap();
    let j = n.manifest();
    assert_eq!(j["files"], 3);
    assert_eq!(j["layout"]["alignment"], 4);
    assert_eq!(j["entries"][2]["path"], "/model/player.nmd");
}

#[test]
fn malformed_inputs_are_errors() {
    let bytes = sample().to_bytes().unwrap();
    assert!(Narc::parse(&bytes[..10]).is_err());
    let mut b = bytes.clone();
    b[0] = b'X';
    assert!(Narc::parse(&b).is_err());
    let mut b = bytes.clone();
    b[6] = 0x02; // version 0x0102
    assert!(matches!(Narc::parse(&b), Err(NarcError::Unsupported(_))));
    let mut b = bytes.clone();
    b[16] = b'X'; // FATB kind
    assert!(matches!(Narc::parse(&b), Err(NarcError::Malformed(_))));
    let mut b = bytes.clone();
    b[24] = 4; // numFiles 4 with 3 records
    assert!(matches!(Narc::parse(&b), Err(NarcError::Malformed(_))));
    let mut b = bytes.clone();
    b[32] = 0xF0; // file 0 end past FIMG
    assert!(matches!(Narc::parse(&b), Err(NarcError::Table(_))));
    let mut b = bytes;
    b[8] = 0xFF; // fileSize past the buffer
    assert!(matches!(Narc::parse(&b), Err(NarcError::Framing(_))));
}

#[test]
fn unnamed_root_record_is_the_shipped_form() {
    let mut b = NarcBuilder::without_names();
    b.add("", vec![7; 6]).unwrap();
    let bytes = b.build().unwrap().to_bytes().unwrap();
    // FNTB right after a one-record FATB: kind, size 16, then the 8-byte root record
    // with dirEntryStart 4, dirEntryFileID 0, one directory.
    let fntb = 16 + 12 + 8;
    assert_eq!(&bytes[fntb..fntb + 4], b"BTNF");
    assert_eq!(&bytes[fntb + 4..fntb + 8], &16u32.to_le_bytes());
    assert_eq!(&bytes[fntb + 8..fntb + 16], &[4, 0, 0, 0, 0, 0, 1, 0]);
    let n = Narc::parse(&bytes).unwrap();
    assert!(!n.has_names());
    assert_eq!(
        n.extract_path(0).unwrap(),
        std::path::PathBuf::from("file_00000.bin")
    );
    assert_eq!(n.detect_layout(), Some(Layout::default()));
    // A root run at offset 4 must terminate there.
    let mut bad = bytes;
    bad[fntb + 12] = 1; // dirEntryFileID 1: low byte is not a terminator
    assert!(Narc::parse(&bad).is_err());
}

#[test]
fn host_components_are_escaped() {
    assert_eq!(host_component("a.bin"), "a.bin");
    assert_eq!(host_component("C:"), "C%3A");
    assert_eq!(host_component(".."), "%2E%2E");
    assert_eq!(host_component("50%"), "50%25");
}
