//! Opt-in corpus round-trip: every `*.bin` under the directories in `NDS_G2D_CORPUS`
//! (colon-separated; laid out `<SIG>/<title>/<file>.bin`) must parse and write back
//! byte-identically. Skips when unset; `NDS_G2D_CORPUS_REQUIRED=1` makes that a failure.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nds_g2d::{CharacterLayout, G2dFile};

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "bin") {
            out.push(p);
        }
    }
}

#[test]
fn corpus_round_trip() {
    let Some(dirs) = std::env::var_os("NDS_G2D_CORPUS") else {
        assert!(
            std::env::var_os("NDS_G2D_CORPUS_REQUIRED").is_none(),
            "NDS_G2D_CORPUS is not set"
        );
        eprintln!("NDS_G2D_CORPUS not set; skipping");
        return;
    };
    let mut files = Vec::new();
    for d in std::env::split_paths(&dirs) {
        walk(&d, &mut files);
    }
    assert!(!files.is_empty(), "no samples found");
    let mut ok: BTreeMap<&str, usize> = BTreeMap::new();
    let mut failures = Vec::new();
    for p in &files {
        let data = std::fs::read(p).unwrap();
        match G2dFile::parse(&data) {
            Ok(f) if f.to_bytes() == data => {
                let key = match &f {
                    G2dFile::Palette(p) if p.is_ncpr() => "NCPR",
                    G2dFile::Palette(_) => "NCLR",
                    G2dFile::Character(c) if c.characters().layout() == CharacterLayout::Bitmap => {
                        "NCBR"
                    }
                    G2dFile::Character(_) => "NCGR",
                    G2dFile::Screen(_) => "NSCR",
                };
                *ok.entry(key).or_insert(0) += 1;
            }
            Ok(_) => failures.push(format!("{}: write differs", p.display())),
            Err(e) => failures.push(format!("{}: {e}", p.display())),
        }
    }
    eprintln!("round-trip ok: {ok:?}; failures: {}", failures.len());
    for f in &failures {
        eprintln!("  {f}");
    }
    assert!(failures.is_empty(), "{} corpus failures", failures.len());
}
