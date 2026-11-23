//! Optional sweep over real dumps: `NDSKIT_SAMPLES=<dir of .nds>` (never committed).
//!
//! For every image: every FAT file walks to an in-bounds extent; the FNT, FAT and
//! overlay tables re-serialize byte-identically; an unmodified repack and a repack
//! that supplies every file from its extracted bytes are byte-identical; and growing
//! one file relocates only that file.

use nds_fs::{overlay, FileKind, FileSystem, Repacker};

#[test]
fn corpus_sweep() {
    let Ok(dir) = std::env::var("NDSKIT_SAMPLES") else {
        return;
    };
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("nds"))
        .collect();
    paths.sort();
    assert!(
        !paths.is_empty(),
        "NDSKIT_SAMPLES set but no .nds files found"
    );
    for path in &paths {
        let name = path.file_name().unwrap().to_string_lossy();
        let image = std::fs::read(path).unwrap();
        let fs = FileSystem::parse(&image).unwrap_or_else(|e| panic!("{name}: {e}"));
        let h = &fs.header;

        let mut named = 0;
        let mut overlays = 0;
        let mut unreferenced = 0;
        for f in fs.files() {
            assert!(
                f.start <= f.end && f.end as usize <= image.len(),
                "{name}: file {} extent out of bounds",
                f.id
            );
            assert_eq!(fs.data(&image, f.id).unwrap().len(), f.len() as usize);
            match f.kind {
                FileKind::Named => {
                    named += 1;
                    let p = f.path.as_deref().unwrap();
                    assert_eq!(fs.lookup(p).unwrap().id, f.id, "{name}: lookup {p}");
                }
                FileKind::Overlay { .. } => overlays += 1,
                FileKind::Unreferenced => unreferenced += 1,
            }
        }

        let t = h.file_name_table;
        let fnt = &image[t.offset as usize..(t.offset + t.size) as usize];
        assert_eq!(fs.fnt.to_bytes().unwrap(), fnt, "{name}: FNT round-trip");
        let t = h.file_allocation_table;
        let fat = &image[t.offset as usize..(t.offset + t.size) as usize];
        assert_eq!(fs.fat.to_bytes(), fat, "{name}: FAT round-trip");
        for (t, entries) in [
            (h.arm9_overlays, &fs.arm9_overlays),
            (h.arm7_overlays, &fs.arm7_overlays),
        ] {
            let raw = &image[t.offset as usize..(t.offset + t.size) as usize];
            assert_eq!(
                overlay::table_to_bytes(entries).unwrap(),
                raw,
                "{name}: OVT round-trip"
            );
        }

        let out = Repacker::new(&image).unwrap().build().unwrap();
        assert!(out.image == image, "{name}: unmodified repack differs");

        let mut r = Repacker::new(&image).unwrap();
        for f in fs.files() {
            r.replace(f.id, fs.data(&image, f.id).unwrap().to_vec())
                .unwrap();
        }
        let out = r.build().unwrap();
        assert!(out.image == image, "{name}: repack from files differs");

        // Grow the smallest non-empty file by 4 KiB (past any 512-byte slack, so it
        // relocates); only it may move.
        if let Some(f) = fs
            .files()
            .iter()
            .filter(|f| !f.is_empty())
            .min_by_key(|f| f.len())
        {
            let mut grown = fs.data(&image, f.id).unwrap().to_vec();
            grown.resize(grown.len() + 0x1000, 0x5A);
            let mut r = Repacker::new(&image).unwrap();
            r.replace(f.id, grown.clone()).unwrap();
            match r.build() {
                Ok(out) => {
                    assert_eq!(out.relocated, [f.id], "{name}: grown file relocates");
                    let fs2 = FileSystem::parse(&out.image).unwrap();
                    assert_eq!(fs2.data(&out.image, f.id).unwrap(), grown);
                    assert!(nds_rom::Header::parse(&out.image).unwrap().header_crc16_ok);
                    for g in fs.files().iter().filter(|g| g.id != f.id) {
                        assert_eq!(
                            fs2.data(&out.image, g.id).unwrap(),
                            fs.data(&image, g.id).unwrap(),
                            "{name}: file {} changed",
                            g.id
                        );
                        let g2 = fs2.file(g.id).unwrap();
                        assert_eq!((g2.start, g2.end), (g.start, g.end));
                    }
                }
                // A cartridge already full to capacity cannot take the growth.
                Err(e) => eprintln!("{name}: growth refused: {e}"),
            }
        }

        eprintln!(
            "{name}: {} FAT ids ({named} named, {overlays} overlays, {unreferenced} \
             unreferenced), {} dirs; tables + repack byte-identical",
            fs.files().len(),
            fs.dirs().len()
        );
    }
    eprintln!("corpus sweep: {} images ok", paths.len());
}
