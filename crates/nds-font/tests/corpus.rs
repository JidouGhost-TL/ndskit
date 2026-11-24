//! Optional sweep over real fonts: `NDSKIT_NFTR_SAMPLES=<dir of .nftr>` (never committed).
//!
//! Every sample must parse strictly and write back byte-identically; every export
//! (glyph sheet, JSON metrics, BDF) and a text render must succeed. Prints counts by
//! version, encoding, bpp, flags and map method, plus lint findings.
use std::collections::BTreeMap;

use nds_font::{
    glyph_sheet, metrics_json, render_codes, Font, FontBlock, RenderOptions, SheetOptions,
};

#[test]
fn corpus_sweep() {
    let Ok(dir) = std::env::var("NDSKIT_NFTR_SAMPLES") else {
        return;
    };
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("nftr"))
        .collect();
    paths.sort();
    assert!(
        !paths.is_empty(),
        "NDSKIT_NFTR_SAMPLES set but no .nftr files"
    );
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut bump = |k: String| *counts.entry(k).or_default() += 1;
    let mut failures = Vec::new();
    let mut lints = 0;
    let mut ok = 0;
    for path in &paths {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let data = std::fs::read(path).unwrap();
        let font = match Font::parse(&data) {
            Ok(f) => f,
            Err(e) => {
                failures.push(format!("{name}: parse: {e}"));
                continue;
            }
        };
        match font.to_bytes() {
            Ok(out) if out == data => {}
            Ok(out) => {
                let at = out.iter().zip(&data).position(|(a, b)| a != b);
                failures.push(format!(
                    "{name}: write differs (len {} vs {}, first diff {at:?})",
                    out.len(),
                    data.len()
                ));
                continue;
            }
            Err(e) => {
                failures.push(format!("{name}: write: {e}"));
                continue;
            }
        }
        let g = font.glyphs();
        bump(format!("version {:#06x}", font.version));
        bump(format!("encoding {}", font.encoding().name()));
        bump(format!("bpp {}", g.bpp));
        bump(format!("flags {:#04x}", g.flags));
        for b in &font.blocks {
            match b {
                FontBlock::Map(m) => bump(format!("map {}", m.method.name())),
                FontBlock::Widths(_) => bump("width blocks".into()),
                FontBlock::Other { kind, .. } => bump(format!("other block {kind:?}")),
                _ => {}
            }
        }
        for l in font.lint() {
            lints += 1;
            println!("lint {name}: {l}");
        }
        if let Err(e) = glyph_sheet(&font, &SheetOptions::default()) {
            failures.push(format!("{name}: sheet: {e}"));
        }
        let j = metrics_json(&font);
        assert_eq!(j["glyph_count"], g.glyph_count());
        let _ = nds_font::bdf(&font, "sample");
        let codes: Vec<u16> = font.mapping().iter().take(40).map(|p| p.0).collect();
        if let Err(e) = render_codes(&font, &codes, &RenderOptions::default()) {
            failures.push(format!("{name}: render: {e}"));
        }
        ok += 1;
    }
    for (k, v) in &counts {
        println!("{k:24} {v}");
    }
    println!(
        "NFTR corpus: {} samples, {ok} round-tripped byte-identically, {} failures, {lints} lint findings",
        paths.len(),
        failures.len()
    );
    for f in &failures {
        println!("FAIL {f}");
    }
    assert!(failures.is_empty(), "{} failures", failures.len());
}
