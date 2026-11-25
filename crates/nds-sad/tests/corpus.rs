//! Golden-corpus tests over real `sadl` stream audio (see `CONVENTIONS.md`, "Corpus
//! tests").
//!
//! Key: `sad-stream`. Each digest records the header fields, whether the file writes back
//! byte-identically and, for the IMA-ADPCM codecs this crate decodes, a hash of the PCM.
//! Codecs kept opaque are a coverage atom, not a failure.
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use nds_sad::Sad;
use serde_json::{json, Value};

struct Subject;

impl Digest for Subject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let s = Sad::parse(bytes).map_err(|e| formatkit_core::Error::Malformed(e.to_string()))?;
        let mut c = BTreeSet::new();
        c.insert(format!("codec:{}", s.codec_name()));
        c.insert(format!("revision:{:02x}", s.revision()));
        c.insert(format!("channels:{}", s.channels()));
        c.insert(format!("tail:{}", s.tail));
        if s.header.len() != 0x100 {
            c.insert(format!("data-start:0x{:x}", s.header.len()));
        }
        if bytes[8..12] == [0; 4] {
            c.insert("size-field:zero".into());
        }
        let pcm = match s.decode() {
            None => {
                c.insert("decode:none".into());
                Value::Null
            }
            Some(r) => {
                let p = r.map_err(|e| formatkit_core::Error::Malformed(e.to_string()))?;
                let mut b = Vec::new();
                for ch in &p {
                    for v in ch {
                        b.extend_from_slice(&v.to_le_bytes());
                    }
                }
                json!({"samples": p.first().map_or(0, Vec::len), "hash": hash_bytes(&b)})
            }
        };
        let rt = s.to_bytes() == bytes;
        if !rt {
            c.insert("roundtrip:differs".into());
        }
        let d = json!({
            "fields": s.to_json(),
            "pcm": pcm,
            "roundtrip_ok": rt,
            "coverage": c,
        });
        with_file_hash(d, bytes)
    }
}

#[test]
fn sad_stream_matches_spec() {
    formatkit_corpus_test::run_dir("sad-stream", &Subject);
}
