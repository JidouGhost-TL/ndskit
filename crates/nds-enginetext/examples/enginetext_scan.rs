//! Parse and rewrite every file under the given directories; print a tally.
//!
//! `cargo run --release -p nds-enginetext --example enginetext_scan -- [--manifest] <dir>...`

use std::collections::BTreeMap;
use std::path::Path;

use nds_enginetext::{CommentText, Kind, LabelDefs, Manifest, TagInfo};

fn walk(p: &Path, out: &mut Vec<std::path::PathBuf>) {
    if p.is_dir() {
        for e in std::fs::read_dir(p).unwrap().flatten() {
            walk(&e.path(), out);
        }
    } else {
        out.push(p.to_path_buf());
    }
}

fn main() {
    let mut files = Vec::new();
    let mut manifest = false;
    for a in std::env::args().skip(1) {
        if a == "--manifest" {
            manifest = true;
            continue;
        }
        walk(Path::new(&a), &mut files);
    }
    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    for f in files {
        let d = std::fs::read(&f).unwrap();
        let kind = nds_enginetext::probe(&d).or_else(|| {
            (manifest && nds_enginetext::manifest::probe(&d)).then_some(Kind::Manifest)
        });
        let r: Result<Vec<u8>, String> = match kind {
            None => {
                *tally.entry("not recognized".into()).or_default() += 1;
                continue;
            }
            Some(Kind::TagInfo) => TagInfo::parse(&d)
                .map(|m| m.to_bytes())
                .map_err(|e| e.to_string()),
            Some(Kind::LabelDefs) => LabelDefs::parse(&d)
                .map(|m| m.to_bytes())
                .map_err(|e| e.to_string()),
            Some(Kind::CommentText) => CommentText::parse(&d)
                .map(|m| m.to_bytes())
                .map_err(|e| e.to_string()),
            Some(Kind::Manifest) => Manifest::parse(&d)
                .map(|m| m.to_bytes())
                .map_err(|e| e.to_string()),
        };
        let name = kind.unwrap().name();
        let key = match r {
            Ok(w) if w == d => format!("{name} roundtrip"),
            Ok(_) => format!("{name} DIFFERS"),
            Err(e) => {
                let k = format!("{name} error {e}");
                if !tally.contains_key(&k) {
                    eprintln!("{}: {e}", f.display());
                }
                k
            }
        };
        *tally.entry(key).or_default() += 1;
    }
    for (k, v) in tally {
        println!("{v:8} {k}");
    }
}
