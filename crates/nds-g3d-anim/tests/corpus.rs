//! Golden-corpus tests over real G3D animation files (see `CONVENTIONS.md`,
//! "Corpus tests").
//!
//! One key per file kind: `g3d-bca0`, `g3d-btp0`, `g3d-bta0`, `g3d-bma0`, `g3d-bva0`.
//! The digest records the framing, per-animation header fields, whether the file
//! writes back byte-identically, a hash of the JSON export and, for joint animations,
//! a hash of the glTF document. Skips unless `FORMATKIT_CORPUS_DIR` is set; run
//! through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use nds_g3d_anim::{gltf, AnimFile, AnmHeader, AnyAnim, Kind};
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

/// Framing and per-animation header facts shared by every kind.
fn set_json<A>(
    f: &AnimFile<A>,
    header: impl Fn(&A) -> &AnmHeader,
    coverage: &mut BTreeSet<String>,
) -> Value {
    if !f.frame.extra.is_empty() {
        coverage.insert("framing:extra-blocks".into());
    }
    if !f.frame.filler.is_empty() {
        coverage.insert("framing:filler".into());
    }
    if f.frame.tail_len != 0 {
        coverage.insert("framing:tail".into());
    }
    if !f.frame.trailing.is_empty() {
        coverage.insert(
            if f.frame.trailing.iter().all(|&b| b == 0) {
                "framing:trailing-zero"
            } else {
                "framing:trailing-data"
            }
            .into(),
        );
    }
    if !f.residue.is_empty() {
        coverage.insert("residue:present".into());
    }
    coverage.insert(format!("version:{:#06x}", f.frame.header.version));
    let headers: Vec<Value> = f
        .anims
        .iter()
        .map(|a| {
            let h = header(a);
            coverage.insert(format!("revision:{}", h.revision));
            json!([h.category0, h.revision, h.category1])
        })
        .collect();
    coverage.insert(
        match f.anims.len() {
            0 => "set:empty",
            1 => "set:single",
            _ => "set:multiple",
        }
        .into(),
    );
    let mut v = json!({
        "version": f.frame.header.version,
        "blocks": f.frame.offsets.len(),
        "block_size": f.block_size,
        "extra_blocks": f.frame.extra.len(),
        "filler_bytes": f.frame.filler.len(),
        "tail_len": f.frame.tail_len,
        "residue_bytes": f.residue.len(),
        "headers": headers,
    });
    // Present only for files with bytes after `fileSize`, so other digests are unchanged.
    if !f.frame.trailing.is_empty() {
        v["trailing"] = json!(f.frame.trailing.len());
    }
    v
}

struct AnimSubject(Kind);

impl Digest for AnimSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        if Kind::sniff(bytes) != Some(self.0) {
            return Err(malformed("signature", "not this key's animation kind"));
        }
        let parsed = AnyAnim::parse(bytes).map_err(|e| malformed("parse", e))?;
        let out = parsed.to_bytes().map_err(|e| malformed("write", e))?;
        let roundtrip_ok = out == bytes;
        let mut coverage = BTreeSet::new();
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let mut gltf_hash = Value::Null;
        let set = match &parsed {
            AnyAnim::Joint(f) => {
                for a in &f.anims {
                    if !a.packed3.is_empty() {
                        coverage.insert("rot:packed-pivot".into());
                    }
                    if !a.packed5.is_empty() {
                        coverage.insert("rot:packed-euler".into());
                    }
                    for bit in 0..32 {
                        if a.flag & (1 << bit) != 0 {
                            coverage.insert(format!("joint-flag:{bit}"));
                        }
                    }
                }
                let (doc, stats) = gltf::nsbca_to_gltf(f, &gltf::GltfOptions::default());
                if stats.reflections > 0 {
                    coverage.insert("gltf:reflection".into());
                }
                if stats.base_tracks_skipped > 0 {
                    coverage.insert("gltf:base-tracks-skipped".into());
                }
                gltf_hash = json!({
                    "doc_hash": hash_bytes(doc.to_string().as_bytes()),
                    "channels": stats.channels,
                    "reflections": stats.reflections,
                    "base_tracks_skipped": stats.base_tracks_skipped,
                });
                set_json(f, |a| &a.header, &mut coverage)
            }
            AnyAnim::TexPattern(f) => set_json(f, |a| &a.header, &mut coverage),
            AnyAnim::TexSrt(f) => set_json(f, |a| &a.header, &mut coverage),
            AnyAnim::MatColor(f) => set_json(f, |a| &a.header, &mut coverage),
            AnyAnim::Visibility(f) => set_json(f, |a| &a.header, &mut coverage),
        };
        let exported = parsed.to_json();
        let exported_count = exported["animations"].as_array().map(Vec::len);
        if exported_count != Some(parsed.len()) {
            return Err(malformed("json", "animation count differs from the set"));
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "animations": parsed.len(),
                "set": set,
                "json_hash": hash_bytes(exported.to_string().as_bytes()),
                "gltf": gltf_hash,
            }),
            bytes,
        )
    }
}

#[test]
fn g3d_bca0_matches_spec() {
    formatkit_corpus_test::run_dir("g3d-bca0", &AnimSubject(Kind::Joint));
}

#[test]
fn g3d_btp0_matches_spec() {
    formatkit_corpus_test::run_dir("g3d-btp0", &AnimSubject(Kind::TexPattern));
}

#[test]
fn g3d_bta0_matches_spec() {
    formatkit_corpus_test::run_dir("g3d-bta0", &AnimSubject(Kind::TexSrt));
}

#[test]
fn g3d_bma0_matches_spec() {
    formatkit_corpus_test::run_dir("g3d-bma0", &AnimSubject(Kind::MatColor));
}

#[test]
fn g3d_bva0_matches_spec() {
    formatkit_corpus_test::run_dir("g3d-bva0", &AnimSubject(Kind::Visibility));
}
