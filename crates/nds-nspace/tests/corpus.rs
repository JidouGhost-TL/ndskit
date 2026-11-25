//! Golden-corpus test over nSpace `BDL0` model files (see `CONVENTIONS.md`, "Corpus
//! tests"). Key `nspace-bdl0`: the header, model set and bindings, whether the file
//! writes back exactly, and the decoded RGBA of every exported texture/palette pair.
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use nds_nspace::{ModelFile, Textures};
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

struct Bdl0;

impl Digest for Bdl0 {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let m = ModelFile::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut cov = BTreeSet::new();
        let roundtrip_ok = m.to_bytes() == bytes;
        if !roundtrip_ok {
            cov.insert("roundtrip:differs".to_string());
        }
        cov.insert(format!("version:{}", m.version));
        cov.insert(format!("models:{}", m.models.len().min(3)));
        let mut decoded = Vec::new();
        match &m.textures {
            None => {
                cov.insert("textures:none".into());
            }
            Some(Textures::Raw { reason, .. }) => {
                cov.insert("textures:raw".into());
                decoded.push(json!({"raw": reason}));
            }
            Some(Textures::Parsed(t)) => {
                cov.insert("textures:tex0".into());
                for (ti, pi, bound) in m.texture_pairs() {
                    let d = t.decode(ti, pi).map_err(|e| malformed("decode", e))?;
                    cov.insert(format!("pair:{}", if bound { "bound" } else { "guessed" }));
                    decoded.push(json!({"texture": ti, "palette": pi, "bound": bound,
                                        "rgba_hash": hash_bytes(&d.image.rgba)}));
                }
            }
        }
        let j = m.to_json();
        let v = json!({
            "version": m.version,
            "block_count": m.block_count,
            "models": m.models.len(),
            "json_hash": hash_bytes(&serde_json::to_vec(&j).unwrap()),
            "decoded": decoded,
            "roundtrip_ok": roundtrip_ok,
            "coverage": cov,
        });
        with_file_hash(v, bytes)
    }
}

#[test]
fn nspace_bdl0_matches_spec() {
    formatkit_corpus_test::run_dir("nspace-bdl0", &Bdl0);
}
