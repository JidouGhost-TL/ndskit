//! Golden-corpus test over real cartridge images (see `CONVENTIONS.md`, "Corpus tests").
//!
//! Key `rom-filesystem`: one image per sample. The digest records the file and
//! directory structure (names and sizes reduced to hashes), whether the FNT, FAT and
//! overlay tables re-serialize byte-identically, whether an unmodified repack and a
//! repack that supplies every file from its extracted bytes reproduce the image, and
//! whether growing the smallest non-empty file relocates only that file and leaves
//! every other file and extent unchanged. Skips unless `FORMATKIT_CORPUS_DIR` is set;
//! run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{archive_digest, with_file_hash, Args, Digest, HashStream};
use nds_fs::{overlay, FileKind, FileSystem, Repacker};
use serde_json::json;

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn slice(image: &[u8], offset: u32, size: u32) -> formatkit_core::Result<&[u8]> {
    let (o, s) = (offset as usize, size as usize);
    image
        .get(
            o..o.checked_add(s)
                .ok_or_else(|| malformed("table", "overflow"))?,
        )
        .ok_or_else(|| malformed("table", "out of bounds"))
}

struct FilesystemSubject;

impl Digest for FilesystemSubject {
    fn digest(&self, image: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let fs = FileSystem::parse(image).map_err(|e| malformed("parse", e))?;
        let h = &fs.header;
        let mut coverage = BTreeSet::new();

        let (mut named, mut overlays, mut unreferenced, mut empty) = (0, 0, 0, 0);
        let mut lookups_ok = true;
        let mut contents = HashStream::new();
        let mut names = Vec::new();
        let mut sizes = Vec::new();
        for f in fs.files() {
            let data = fs.data(image, f.id).map_err(|e| malformed("file", e))?;
            if data.len() != f.len() as usize {
                return Err(malformed("file", format!("{} extent", f.id)));
            }
            contents.update(data);
            if f.is_empty() {
                empty += 1;
            }
            match f.kind {
                FileKind::Named => {
                    named += 1;
                    let p = f.path.as_deref().unwrap_or("");
                    lookups_ok &= fs.lookup(p).map(|g| g.id) == Some(f.id);
                }
                FileKind::Overlay { .. } => overlays += 1,
                FileKind::Unreferenced => unreferenced += 1,
            }
            names.push(f.path.clone().unwrap_or_default());
            sizes.push(u64::from(f.len()));
        }
        coverage.insert(format!(
            "overlays:{}",
            if overlays == 0 { "none" } else { "present" }
        ));
        if unreferenced > 0 {
            coverage.insert("files:unreferenced".into());
        }
        if empty > 0 {
            coverage.insert("files:empty".into());
        }
        if fs.arm9_overlays.iter().any(|o| o.is_compressed()) {
            coverage.insert("overlays:compressed".into());
        }
        if !fs.arm7_overlays.is_empty() {
            coverage.insert("overlays:arm7".into());
        }
        if fs.dirs().len() > 1 {
            coverage.insert("fnt:subdirectories".into());
        } else {
            coverage.insert("fnt:root-only".into());
        }

        let t = h.file_name_table;
        let fnt_ok =
            fs.fnt.to_bytes().map_err(|e| malformed("fnt", e))? == slice(image, t.offset, t.size)?;
        let t = h.file_allocation_table;
        let fat_ok = fs.fat.to_bytes() == slice(image, t.offset, t.size)?;
        let mut ovt_ok = true;
        for (t, entries) in [
            (h.arm9_overlays, &fs.arm9_overlays),
            (h.arm7_overlays, &fs.arm7_overlays),
        ] {
            ovt_ok &= overlay::table_to_bytes(entries).map_err(|e| malformed("ovt", e))?
                == slice(image, t.offset, t.size)?;
        }
        for (ok, what) in [(fnt_ok, "fnt"), (fat_ok, "fat"), (ovt_ok, "ovt")] {
            if !ok {
                coverage.insert(format!("{what}:roundtrip-differs"));
            }
        }

        let repack = Repacker::new(image).map_err(|e| malformed("repacker", e))?;
        let unmodified_ok = repack.build().map_err(|e| malformed("repack", e))?.image == image;
        let mut r = Repacker::new(image).map_err(|e| malformed("repacker", e))?;
        for f in fs.files() {
            let data = fs.data(image, f.id).map_err(|e| malformed("file", e))?;
            r.replace(f.id, data.to_vec())
                .map_err(|e| malformed("replace", e))?;
        }
        let from_files_ok = r.build().map_err(|e| malformed("repack", e))?.image == image;
        if !unmodified_ok || !from_files_ok {
            coverage.insert("repack:differs".into());
        }

        // Grow the smallest non-empty file by 4 KiB (past any 512-byte slack, so it
        // relocates); only it may move.
        let growth = match fs
            .files()
            .iter()
            .filter(|f| !f.is_empty())
            .min_by_key(|f| f.len())
        {
            None => serde_json::Value::Null,
            Some(f) => {
                let mut grown = fs
                    .data(image, f.id)
                    .map_err(|e| malformed("file", e))?
                    .to_vec();
                grown.resize(grown.len() + 0x1000, 0x5A);
                let mut r = Repacker::new(image).map_err(|e| malformed("repacker", e))?;
                r.replace(f.id, grown.clone())
                    .map_err(|e| malformed("replace", e))?;
                match r.build() {
                    Ok(out) => {
                        let fs2 =
                            FileSystem::parse(&out.image).map_err(|e| malformed("reparse", e))?;
                        let mut others_ok = true;
                        for g in fs.files().iter().filter(|g| g.id != f.id) {
                            let g2 = fs2
                                .file(g.id)
                                .ok_or_else(|| malformed("reparse", "file lost"))?;
                            others_ok &= (g2.start, g2.end) == (g.start, g.end)
                                && fs2.data(&out.image, g.id).ok() == fs.data(image, g.id).ok();
                        }
                        let ok = out.relocated == [f.id]
                            && fs2.data(&out.image, f.id).ok() == Some(&grown[..])
                            && others_ok
                            && nds_rom::Header::parse(&out.image).is_ok_and(|h| h.header_crc16_ok);
                        coverage.insert(format!("growth:{}", if ok { "ok" } else { "differs" }));
                        json!({"ok": ok, "relocated": out.relocated.len()})
                    }
                    // A cartridge already full to capacity cannot take the growth.
                    Err(_) => {
                        coverage.insert("growth:refused".into());
                        json!({"ok": null})
                    }
                }
            }
        };

        let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
        with_file_hash(
            json!({
                "coverage": coverage,
                "files": fs.files().len(),
                "named": named,
                "overlay_files": overlays,
                "unreferenced": unreferenced,
                "empty": empty,
                "dirs": fs.dirs().len(),
                "arm9_overlays": fs.arm9_overlays.len(),
                "arm7_overlays": fs.arm7_overlays.len(),
                "lookups_ok": lookups_ok,
                "tables": archive_digest(&name_refs, &sizes),
                "contents_hash": contents.finish(),
                "fnt_ok": fnt_ok,
                "fat_ok": fat_ok,
                "ovt_ok": ovt_ok,
                "repack_unmodified_ok": unmodified_ok,
                "repack_from_files_ok": from_files_ok,
                "growth": growth,
            }),
            image,
        )
    }
}

#[test]
fn rom_filesystem_matches_spec() {
    formatkit_corpus_test::run_dir("rom-filesystem", &FilesystemSubject);
}
