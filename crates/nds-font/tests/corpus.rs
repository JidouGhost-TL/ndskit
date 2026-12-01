//! Golden-corpus test over real fonts (see `CONVENTIONS.md`, "Corpus tests").
//!
//! Key `nitro-nftr`: one NFTR per sample. The digest records the parsed header and
//! glyph-block fields, whether the font writes back byte-identically, and content
//! hashes of every export: decoded glyph pixels, the glyph sheet, a text render of the
//! first mapped codes, the BDF and the metrics JSON. Skips unless
//! `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use nds_font::{
    bdf, glyph_sheet, metrics_json, render_codes, Font, FontBlock, RenderOptions, SheetOptions,
};
use serde_json::json;

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

struct NftrSubject;

impl Digest for NftrSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let font = Font::parse(bytes).map_err(|e| malformed("parse", e))?;
        let out = font.to_bytes().map_err(|e| malformed("write", e))?;
        let roundtrip_ok = out == bytes;

        let g = font.glyphs();
        let info = font.info();
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("version:{:#06x}", font.version));
        coverage.insert(format!("encoding:{}", font.encoding().name()));
        coverage.insert(format!("bpp:{}", g.bpp));
        coverage.insert(format!("vertical:{}", g.is_vertical()));
        coverage.insert(format!("rotation:{}", g.rotation_degrees()));
        coverage.insert(format!("font-type:{}", info.font_type));
        if !info.extension.is_empty() {
            coverage.insert("info:extension".into());
        }
        if !font.header_extension.is_empty() {
            coverage.insert("header:extension".into());
        }
        if !font.slack.is_empty() {
            coverage.insert("framing:slack".into());
        }
        if g.width_prefix {
            coverage.insert("cells:width-prefix".into());
        }
        if let Some(l) = &font.loose {
            coverage.insert("framing:loose".into());
            if l.size_shortfall.iter().any(|&p| p != 0) {
                coverage.insert("framing:size-without-padding".into());
            }
        }
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }

        let mut maps = Vec::new();
        let mut width_blocks = 0usize;
        let mut other_blocks = Vec::new();
        for b in &font.blocks {
            match b {
                FontBlock::Map(m) => {
                    coverage.insert(format!("map:{}", m.method.name()));
                    if m.dangling_next.is_some() {
                        coverage.insert("map:dangling-next".into());
                    }
                    maps.push(json!({
                        "method": m.method.name(),
                        "begin": m.ccode_begin,
                        "end": m.ccode_end,
                    }));
                }
                FontBlock::Widths(_) => width_blocks += 1,
                FontBlock::Other { kind, .. } => {
                    let sig = String::from_utf8_lossy(kind).into_owned();
                    coverage.insert(format!("block:other-{sig}"));
                    other_blocks.push(sig);
                }
                _ => {}
            }
        }
        coverage.insert(format!(
            "widths:{}",
            match width_blocks {
                0 => "none",
                1 => "single",
                _ => "chained",
            }
        ));
        if maps.len() > 1 {
            coverage.insert("map:chained".into());
        }
        let lints = font.lint();
        if !lints.is_empty() {
            coverage.insert("lint:findings".into());
        }

        let mut pixels = Vec::new();
        for i in 0..g.glyph_count() {
            let p = g
                .glyph_pixels(i)
                .ok_or_else(|| malformed("glyph", format!("glyph {i} out of range")))?;
            pixels.extend_from_slice(&p);
        }
        let sheet =
            glyph_sheet(&font, &SheetOptions::default()).map_err(|e| malformed("sheet", e))?;
        let codes: Vec<u16> = font.mapping().iter().take(40).map(|p| p.0).collect();
        let render = match render_codes(&font, &codes, &RenderOptions::default()) {
            Ok(img) => json!({
                "width": img.width,
                "height": img.height,
                "rgba_hash": hash_bytes(&img.rgba),
            }),
            Err(formatkit_core::Error::Unsupported(_)) => {
                coverage.insert("render:unsupported".into());
                serde_json::Value::Null
            }
            Err(e) => return Err(malformed("render", e)),
        };
        let metrics = metrics_json(&font);

        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "version": font.version,
                "encoding": font.encoding().name(),
                "font_type": info.font_type,
                "linefeed": info.linefeed,
                "alter_char_index": info.alter_char_index,
                "cell": [g.cell_width, g.cell_height],
                "cell_size": g.cell_size,
                "baseline": g.baseline_pos,
                "max_char_width": g.max_char_width,
                "bpp": g.bpp,
                "flags": g.flags,
                "glyph_count": g.glyph_count(),
                "width_blocks": width_blocks,
                "maps": maps,
                "other_blocks": other_blocks,
                "mapped_codes": font.mapping().len(),
                "lint_findings": lints.len(),
                "glyph_pixels_hash": hash_bytes(&pixels),
                "sheet": {
                    "width": sheet.width,
                    "height": sheet.height,
                    "rgba_hash": hash_bytes(&sheet.rgba),
                },
                "render": render,
                "bdf_hash": hash_bytes(bdf(&font, "sample").as_bytes()),
                "metrics_hash": hash_bytes(metrics.to_string().as_bytes()),
            }),
            bytes,
        )
    }
}

#[test]
fn nitro_nftr_matches_spec() {
    formatkit_corpus_test::run_dir("nitro-nftr", &NftrSubject);
}
