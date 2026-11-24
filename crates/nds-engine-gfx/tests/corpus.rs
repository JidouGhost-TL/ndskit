//! Golden-corpus tests over engine image and data files and GIF (see `CONVENTIONS.md`,
//! "Corpus tests").
//!
//! One key per format: `gif`, `engine-nimg`, `engine-rgca`. Each digest records the parsed fields,
//! whether the file writes back byte-identically and hashes of the decoded output.
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use nds_engine_gfx::gif::{Gif, GifBlock};
use nds_engine_gfx::nimg::{Nimg, Pixels};
use nds_engine_gfx::rgca::Rgca;
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn roundtrip(bytes: &[u8], out: &[u8], coverage: &mut BTreeSet<String>) -> bool {
    let ok = out == bytes;
    if !ok {
        coverage.insert("roundtrip:differs".into());
    }
    ok
}

struct GifSubject;

impl Digest for GifSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let g = Gif::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &g.to_bytes(), &mut coverage);
        coverage.insert(format!("version:{}", String::from_utf8_lossy(&g.version)));
        if g.global_colors.is_some() {
            coverage.insert("color-table:global".into());
        }
        for b in &g.blocks {
            match b {
                GifBlock::Extension { label, .. } => {
                    coverage.insert(format!("extension:{label:#04x}"));
                }
                GifBlock::Image(im) => {
                    coverage.insert(format!("lzw-min-code-size:{}", im.min_code_size));
                    if im.local_colors.is_some() {
                        coverage.insert("color-table:local".into());
                    }
                    if im.interlaced() {
                        coverage.insert("interlaced".into());
                    }
                }
            }
        }
        if !g.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        let frames = g.frames().map_err(|e| malformed("decode", e))?;
        coverage.insert(format!(
            "frames:{}",
            if frames.len() > 1 { "many" } else { "one" }
        ));
        let decoded: Vec<Value> = frames
            .iter()
            .map(|f| json!({"delay": f.delay, "rgba_hash": hash_bytes(&f.image.rgba)}))
            .collect();
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "width": g.width,
                "height": g.height,
                "blocks": g.blocks.len(),
                "trailing": g.trailing.len(),
                "frames": decoded,
            }),
            bytes,
        )
    }
}

struct NimgSubject;

impl Digest for NimgSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let f = Nimg::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        coverage.insert(format!("pixel-type:{}", f.pixel_type.name()));
        coverage.insert(
            match f.pixels {
                Pixels::Raw(_) => "chunk:IPXL",
                Pixels::Compressed(_) => "chunk:CPXL",
            }
            .into(),
        );
        if f.size_is_decoded() {
            coverage.insert("size-field:uncompressed".into());
        }
        let img = f.to_image().map_err(|e| malformed("decode", e))?;
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "size_field": f.size,
                "pixel_type": f.pixel_type.code(),
                "width": f.width,
                "height": f.height,
                "rgba_hash": hash_bytes(&img.rgba),
            }),
            bytes,
        )
    }
}

struct RgcaSubject;

impl Digest for RgcaSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let mut coverage = BTreeSet::new();
        let f = match Rgca::parse(bytes) {
            Ok(f) => f,
            Err(e) => {
                coverage.insert("variant:cut".into());
                Rgca::parse_lenient(bytes).map_err(|_| malformed("parse", e))?
            }
        };
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        coverage.insert(format!("version:{:#06x}", f.version));
        coverage.insert(format!("pixel-format:{}", f.pixel_format));
        coverage.insert(format!("mapping:{:#x}", f.mapping));
        if f.mapping != 0 {
            let nominal = f.width as u64 * f.height as u64 * f.bpp().char_bytes() as u64;
            coverage.insert(format!(
                "1d-shape:{}",
                match nominal.cmp(&(f.size_bytes as u64)) {
                    std::cmp::Ordering::Equal => "fills",
                    std::cmp::Ordering::Greater => "exceeds",
                    std::cmp::Ordering::Less => "short",
                }
            ));
        }
        if !f.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        let chars = f.characters();
        let gray: Vec<u16> = (0..256u16).map(|i| (i >> 3) * 0x421).collect();
        let sheet = nds_g2d::render_character_sheet(&chars, &gray, Default::default())
            .map_err(|e| malformed("render", e))?;
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "file_size": f.file_size,
                "width": f.width,
                "height": f.height,
                "size_bytes": f.size_bytes,
                "data_len": f.data.len(),
                "trailing": f.trailing.len(),
                "chars": chars.char_count(),
                "sheet_rgba_hash": hash_bytes(&sheet.image.rgba),
            }),
            bytes,
        )
    }
}

#[test]
fn gif_matches_spec() {
    formatkit_corpus_test::run_dir("gif", &GifSubject);
}

#[test]
fn engine_nimg_matches_spec() {
    formatkit_corpus_test::run_dir("engine-nimg", &NimgSubject);
}

#[test]
fn engine_rgca_matches_spec() {
    formatkit_corpus_test::run_dir("engine-rgca", &RgcaSubject);
}
