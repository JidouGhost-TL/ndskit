//! Golden-corpus tests over real AOBJ / TBLS / BMP objects (see `CONVENTIONS.md`,
//! "Corpus tests").
//!
//! Keys: `objstream-aobj`, `objstream-tbls`, `objstream-bmp`. Each digest records the
//! typed fields, whether the file writes back byte-identically, and a hash of the decoded
//! data (the AOBJ animation tree, the decompressed tile data, the bitmap's pixel indices).
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use nds_objstream::{Aobj, Bmp, Kind, Tbls};
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

struct Subject(Kind);

fn aobj(bytes: &[u8], c: &mut BTreeSet<String>) -> formatkit_core::Result<Value> {
    let a = Aobj::parse(bytes).map_err(|e| malformed("AOBJ", e))?;
    c.insert(format!("revision:{}", a.revision.name()));
    let parts: usize = a
        .animations
        .iter()
        .flat_map(|x| &x.frames)
        .map(|f| f.parts.len())
        .sum();
    let rects: usize = a
        .animations
        .iter()
        .flat_map(|x| &x.frames)
        .map(|f| f.rects.len())
        .sum();
    let extra: usize = a
        .animations
        .iter()
        .flat_map(|x| &x.frames)
        .map(|f| f.extra.len())
        .sum();
    c.insert(format!("palettes:{}", a.palettes.len().min(2)));
    c.insert(format!(
        "animations:{}",
        if a.animations.len() > 1 {
            "several"
        } else {
            "one-or-none"
        }
    ));
    if rects > 0 {
        c.insert("frames:rects".into());
    }
    if extra > 0 {
        c.insert("frames:extra".into());
    }
    if a.tile_bank.contains(&b'\\') {
        c.insert("names:backslash".into());
    }
    let tree = serde_json::to_vec(&a.to_json()).map_err(|e| malformed("json", e))?;
    Ok(json!({
        "revision": a.revision.name(),
        "tile_bytes": a.tile_bytes,
        "attr": [a.attr_a, a.attr_b],
        "bounds": a.bounds,
        "flags": a.flags,
        "palettes": a.palettes.len(),
        "animations": a.animations.len(),
        "frames": a.frame_count(),
        "parts": parts,
        "rects": rects,
        "extra_bytes": extra,
        "tree_hash": hash_bytes(&tree),
        "roundtrip_ok": a.to_bytes() == bytes,
    }))
}

fn tbls(bytes: &[u8], c: &mut BTreeSet<String>) -> formatkit_core::Result<Value> {
    let t = Tbls::parse(bytes).map_err(|e| malformed("TBLS", e))?;
    c.insert(format!("revision:{}", t.revision.name()));
    c.insert(format!("compressed:{}", t.compressed == 1));
    if t.data_size == 0 {
        c.insert("data:empty".into());
    }
    let data = t.tile_data().map_err(|e| malformed("TBLS data", e))?;
    Ok(json!({
        "revision": t.revision.name(),
        "data_size": t.data_size,
        "compressed": t.compressed == 1,
        "entries": t.entries.as_ref().map(Vec::len),
        "data_hash": hash_bytes(&data),
        "roundtrip_ok": t.to_bytes() == bytes,
    }))
}

fn bmp(bytes: &[u8], c: &mut BTreeSet<String>) -> formatkit_core::Result<Value> {
    let b = Bmp::parse(bytes).map_err(|e| malformed("BMP", e))?;
    c.insert(format!("revision:{}", b.revision.name()));
    let px = b.pixels().map_err(|e| malformed("BMP pixels", e))?;
    if let Some((w, h)) = b.size {
        let area = i64::from(w) * i64::from(h);
        c.insert(format!(
            "pixels:{}",
            match px.len() as i64 {
                0 => "empty",
                n if n == area => "width-by-height",
                n if n < area => "short",
                _ => "long",
            }
        ));
    }
    if b.palette.is_empty() {
        c.insert("palette:default".into());
    }
    Ok(json!({
        "revision": b.revision.name(),
        "size": b.size.map(|s| [s.0, s.1]),
        "stored_bytes": b.payload.len(),
        "pixel_bytes": px.len(),
        "pixel_hash": hash_bytes(&px),
        "palette": nds_objstream::lossy(&b.palette),
        "roundtrip_ok": b.to_bytes() == bytes,
    }))
}

impl Digest for Subject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        if nds_objstream::probe(bytes) != Some(self.0) {
            return Err(malformed(self.0.name(), "signature"));
        }
        let mut c = BTreeSet::new();
        let mut d = match self.0 {
            Kind::Aobj => aobj(bytes, &mut c)?,
            Kind::Tbls => tbls(bytes, &mut c)?,
            Kind::Bmp => bmp(bytes, &mut c)?,
        };
        if d["roundtrip_ok"] != json!(true) {
            c.insert("roundtrip:differs".into());
        }
        d["coverage"] = json!(c);
        with_file_hash(d, bytes)
    }
}

#[test]
fn objstream_aobj_matches_spec() {
    formatkit_corpus_test::run_dir("objstream-aobj", &Subject(Kind::Aobj));
}

#[test]
fn objstream_tbls_matches_spec() {
    formatkit_corpus_test::run_dir("objstream-tbls", &Subject(Kind::Tbls));
}

#[test]
fn objstream_bmp_matches_spec() {
    formatkit_corpus_test::run_dir("objstream-bmp", &Subject(Kind::Bmp));
}
