//! Text survey of one ROM image (corpus tooling, outputs never committed).
//!
//! `survey <rom.nds|-> <label> <out-dir>` walks every data file (tagged streams
//! decompressed, NARC members recursed), builds glyph-order tables from the title's own
//! NFTR fonts, scores every non-NITRO blob under CP1252 / Shift_JIS / UTF-8 / UTF-16 and
//! the glyph tables, and writes `<out-dir>/rows/<label>.jsonl` (one row per blob with
//! some text) plus up to 8 samples per (magic, extension) group to
//! `<out-dir>/samples/<release-key>/`. Large blobs are scored on three 16 KiB windows.
#[path = "common/walk.rs"]
mod walk;

use std::collections::HashMap;
use std::io::Write;

use nds_text::detect::{detect, GlyphTable};
use serde_json::json;
use sha2::{Digest, Sha256};

const WINDOW: usize = 16 * 1024;

fn windows(d: &[u8]) -> Vec<u8> {
    if d.len() <= 4 * WINDOW {
        return d.to_vec();
    }
    let mid = d.len() / 2 - WINDOW / 2;
    [&d[..WINDOW], &d[mid..mid + WINDOW], &d[d.len() - WINDOW..]].concat()
}

fn is_nitro(d: &[u8]) -> bool {
    d.len() >= 16
        && (d[4..6] == [0xFF, 0xFE] || d[4..6] == [0xFE, 0xFF])
        && d[..4].iter().all(|c| c.is_ascii_alphanumeric())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [src, label, out] = args.as_slice() else {
        eprintln!("usage: survey <rom|-> <label> <out-dir>");
        std::process::exit(2);
    };
    let image = walk::read_input(src);
    let key = match nds_rom::Header::parse(&image) {
        Ok(h) => nds_rom::release_key(&h, &image),
        Err(e) => {
            eprintln!("{label}: header: {e}");
            return;
        }
    };
    let blobs = match walk::blobs(&image) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{label}: fs: {e}");
            return;
        }
    };
    drop(image);
    // Glyph tables from the title's fonts (distinct, largest first, at most 3).
    let mut tables: Vec<(String, GlyphTable)> = Vec::new();
    let mut fonts: Vec<(usize, String, GlyphTable)> = blobs
        .iter()
        .filter(|b| b.data.starts_with(b"RTFN"))
        .filter_map(|b| {
            let f = nds_font::Font::parse(&b.data).ok()?;
            Some((
                f.glyphs().glyph_count(),
                b.path.clone(),
                GlyphTable::from_font(&f),
            ))
        })
        .collect();
    fonts.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p, t) in fonts {
        if tables.len() < 3 && !tables.iter().any(|(_, x)| x.chars == t.chars) {
            tables.push((format!("glyphs:{p}"), t));
        }
    }
    let rows_dir = std::path::Path::new(out).join("rows");
    let sample_dir = std::path::Path::new(out).join("samples").join(&key);
    std::fs::create_dir_all(&rows_dir).unwrap();
    let mut w = std::io::BufWriter::new(
        std::fs::File::create(rows_dir.join(format!("{label}.jsonl"))).unwrap(),
    );
    let mut saved: HashMap<(String, String), usize> = HashMap::new();
    let (mut n_blobs, mut n_nitro, mut n_text) = (0usize, 0usize, 0usize);
    for b in &blobs {
        n_blobs += 1;
        // Tiny blobs (palettes, headers) are too short to judge.
        if b.data.len() < 64 {
            continue;
        }
        let magic = walk::magic_key(&b.data);
        let ext = walk::ext_of(&b.path);
        if is_nitro(&b.data) {
            n_nitro += 1;
            continue;
        }
        let win = windows(&b.data);
        let d = detect(&win, &tables, 0.3);
        if d.best_coverage < 0.05 {
            continue;
        }
        n_text += 1;
        let scores: serde_json::Map<String, serde_json::Value> = d
            .scores
            .iter()
            .map(|s| {
                (
                    s.name.clone(),
                    json!((s.coverage * 1000.0).round() / 1000.0),
                )
            })
            .collect();
        let mut row = json!({
            "key": key, "path": b.path, "wrap": b.wrap, "size": b.data.len(),
            "magic": magic, "ext": ext, "best": d.best,
            "cov": (d.best_coverage * 1000.0).round() / 1000.0, "scores": scores,
        });
        if d.best_coverage >= 0.25 {
            let group = (magic.clone(), ext.clone());
            let c = saved.entry(group).or_default();
            if *c < 8 {
                *c += 1;
                std::fs::create_dir_all(&sample_dir).unwrap();
                let sha = format!("{:x}", Sha256::digest(&b.data));
                let name = format!(
                    "{}.{}",
                    &sha[..16],
                    if ext.is_empty() { "bin" } else { &ext }
                );
                let p = sample_dir.join(&name);
                if !p.exists() {
                    std::fs::write(&p, &b.data).unwrap();
                }
                row["sample"] = json!(format!("{key}/{name}"));
            }
        }
        writeln!(w, "{row}").unwrap();
    }
    writeln!(
        w,
        "{}",
        json!({"summary": true, "key": key, "label": label, "blobs": n_blobs,
            "nitro": n_nitro, "text_rows": n_text,
            "glyph_tables": tables.iter().map(|t| &t.0).collect::<Vec<_>>()})
    )
    .unwrap();
}
