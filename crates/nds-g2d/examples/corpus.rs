//! Round-trip every sample under a corpus tree and tally the variants seen.
//!
//! Usage: `corpus <dir>` where `<dir>` holds `<SIG>/<title>/<file>.bin`.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nds_g2d::*;

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "bin") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).expect("corpus dir"));
    let mut ok: BTreeMap<String, usize> = BTreeMap::new();
    let mut titles: BTreeMap<String, std::collections::BTreeSet<String>> = BTreeMap::new();
    let mut fail: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut variants: BTreeMap<String, usize> = BTreeMap::new();
    for p in files(&dir) {
        let data = std::fs::read(&p).unwrap();
        let sig = p
            .parent()
            .and_then(|t| t.parent())
            .and_then(|s| s.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let title = p
            .parent()
            .and_then(|t| t.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let rel = p.strip_prefix(&dir).unwrap().display().to_string();
        match G2dFile::parse(&data) {
            Ok(f) => {
                if f.to_bytes() != data {
                    fail.entry(sig)
                        .or_default()
                        .push(format!("{rel}: write differs"));
                    continue;
                }
                let mut v = |k: String| *variants.entry(k).or_insert(0) += 1;
                let mut key = sig.clone();
                match &f {
                    G2dFile::Palette(p) => {
                        let d = p.palette();
                        v(format!(
                            "NCLR fmt={:?} ext={} pcmp={}",
                            d.format,
                            d.is_extended(),
                            p.compress_info().is_some()
                        ));
                        for o in p.other_blocks() {
                            v(format!("NCLR block {:?}", o.kind));
                        }
                    }
                    G2dFile::Character(c) => {
                        let d = c.characters();
                        if d.layout() == CharacterLayout::Bitmap {
                            key = "NCBR".into();
                        }
                        v(format!(
                            "{key} {:?} {:?} {:?} vram={} cpos={}",
                            d.bpp(),
                            d.mapping,
                            d.layout(),
                            d.is_vram_transfer(),
                            c.position().is_some()
                        ));
                        if !d.tail.is_empty() {
                            v(format!("{key} CHAR tail"));
                        }
                        for o in c.other_blocks() {
                            v(format!("{key} block {:?}", o.kind));
                        }
                    }
                    G2dFile::Screen(s) => {
                        let d = s.screen();
                        v(format!("NSCR {:?} {:?}", d.format, d.color_mode));
                        for o in s.other_blocks() {
                            v(format!("NSCR block {:?}", o.kind));
                        }
                    }
                }
                let fr = match &f {
                    G2dFile::Palette(p) => &p.frame,
                    G2dFile::Character(c) => &c.frame,
                    G2dFile::Screen(s) => &s.frame,
                };
                if !fr.slack.is_empty() {
                    v(format!("{key} slack"));
                }
                if !fr.trailing.is_empty() {
                    v(format!("{key} trailing"));
                }
                if fr.overrun.is_some() {
                    v(format!("{key} short last block"));
                }
                if fr.declared_file_size.is_some() {
                    v(format!("{key} short fileSize"));
                }
                if !fr.header_extension.is_empty() {
                    v(format!("{key} header extension"));
                }
                v(format!("{key} version {:#06x}", fr.version));
                *ok.entry(key.clone()).or_insert(0) += 1;
                titles.entry(key).or_default().insert(title);
            }
            Err(e) => fail.entry(sig).or_default().push(format!("{rel}: {e}")),
        }
    }
    println!("== round-trip ok (files, titles)");
    for (k, n) in &ok {
        println!("{k}: {n} files, {} titles", titles[k].len());
    }
    println!("== failures");
    for (k, list) in &fail {
        println!("{k}: {}", list.len());
        for l in list.iter().take(12) {
            println!("  {l}");
        }
    }
    println!("== variants");
    for (k, n) in &variants {
        println!("{n:6} {k}");
    }
}
