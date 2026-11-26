//! Golden-corpus tests over real engine text files (see `CONVENTIONS.md`, "Corpus tests").
//!
//! Keys: `enginetext-taginfo` (`<INFO>` records; payload hashes), `enginetext-labeldefs`
//! (converter label headers), `enginetext-comment-text` (comment-led scripts and tables)
//! `enginetext-manifest` (keyword manifests), `enginetext-loch` and `enginetext-rtx`
//! (`.rtx` string tables). Each digest records the typed fields,
//! whether the file writes back byte-identically, and a hash of the decoded text or the
//! extracted payloads.
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use nds_enginetext::labeldefs::Marker;
use nds_enginetext::{decode_bytes, taginfo, CommentText, Kind, LabelDefs, Manifest, TagInfo};
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn json_hash(v: &Value) -> String {
    hash_bytes(&serde_json::to_vec(v).unwrap_or_default())
}

struct Subject(Kind);

impl Digest for Subject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let mut c = BTreeSet::new();
        let (mut d, rt) = match self.0 {
            Kind::TagInfo => {
                let t = TagInfo::parse(bytes).map_err(|e| malformed("<INFO>", e))?;
                let payloads = t.payloads();
                for p in &payloads {
                    c.insert(format!("pad:{}", taginfo::pad_kind(p.pad)));
                    c.insert(format!(
                        "import:{}",
                        if p.filename.is_some() {
                            "named"
                        } else {
                            "unnamed"
                        }
                    ));
                }
                if payloads.is_empty() {
                    c.insert("payloads:none".into());
                }
                let mut classes = t.classes();
                classes.dedup();
                (
                    json!({
                        "records": t.records.len(),
                        "classes": classes,
                        "payloads": payloads.iter().map(|p| json!({
                            "bytes": p.data.len(),
                            "hash": hash_bytes(p.data),
                        })).collect::<Vec<_>>(),
                        "tree_hash": json_hash(&t.to_json()),
                    }),
                    t.to_bytes() == bytes,
                )
            }
            Kind::LabelDefs => {
                let l = LabelDefs::parse(bytes).map_err(|e| malformed("label header", e))?;
                for x in &l.labels {
                    c.insert(format!(
                        "marker:{}",
                        match x.marker {
                            Marker::Comment => "comment",
                            Marker::Bare => "bare",
                            Marker::None => "none",
                        }
                    ));
                    if !x.comment.is_ascii() {
                        c.insert("comment:non-ascii".into());
                    }
                }
                if let Some(r) = l.resource() {
                    c.insert(format!("resource:{r}"));
                }
                (
                    json!({
                        "labels": l.labels.len(),
                        "resource": l.resource(),
                        "banner_lines": l.banner.len(),
                        "labels_hash": json_hash(&l.to_json()),
                    }),
                    l.to_bytes() == bytes,
                )
            }
            Kind::CommentText => {
                let t = CommentText::parse(bytes).map_err(|e| malformed("comment text", e))?;
                let (enc, text) = decode_bytes(bytes);
                c.insert(format!("encoding:{enc}"));
                c.insert(format!("line-ends:{}", t.line_ends()));
                c.insert(format!("calls:{}", !t.calls().is_empty()));
                (
                    json!({
                        "lines": t.lines.len(),
                        "calls": t.calls().len(),
                        "encoding": enc,
                        "text_hash": hash_bytes(text.as_bytes()),
                        "calls_hash": json_hash(&t.to_json()),
                    }),
                    t.to_bytes() == bytes,
                )
            }
            Kind::Manifest => {
                if !nds_enginetext::manifest::probe(bytes) {
                    return Err(malformed("manifest", "first line is not a statement"));
                }
                let m = Manifest::parse(bytes).map_err(|e| malformed("manifest", e))?;
                let st = m.statements();
                for s in &st {
                    if let Some(k) = s.keyword {
                        c.insert(format!("keyword:{}", String::from_utf8_lossy(k)));
                    }
                }
                if m.tokens
                    .iter()
                    .any(|t| t.kind == nds_enginetext::manifest::TokenKind::Comment)
                {
                    c.insert("comments".into());
                }
                (
                    json!({
                        "statements": st.len(),
                        "statements_hash": json_hash(&m.to_json()),
                    }),
                    m.to_bytes() == bytes,
                )
            }
        };
        if !rt {
            c.insert("roundtrip:differs".into());
        }
        d["roundtrip_ok"] = json!(rt);
        d["coverage"] = json!(c);
        with_file_hash(d, bytes)
    }
}

#[test]
fn enginetext_taginfo_matches_spec() {
    formatkit_corpus_test::run_dir("enginetext-taginfo", &Subject(Kind::TagInfo));
}

#[test]
fn enginetext_labeldefs_matches_spec() {
    formatkit_corpus_test::run_dir("enginetext-labeldefs", &Subject(Kind::LabelDefs));
}

#[test]
fn enginetext_comment_text_matches_spec() {
    formatkit_corpus_test::run_dir("enginetext-comment-text", &Subject(Kind::CommentText));
}

#[test]
fn enginetext_manifest_matches_spec() {
    formatkit_corpus_test::run_dir("enginetext-manifest", &Subject(Kind::Manifest));
}

/// `enginetext-loch`: one `LOCH` string table per sample: sections, string count, a hash
/// of the decoded strings, byte-identical write.
struct LochSubject;

impl Digest for LochSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_enginetext::loch::Loch;
        let l = Loch::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut c = BTreeSet::new();
        c.insert(format!("sections:{}", l.sections.len()));
        let texts = l.texts();
        if texts.iter().any(|t| !t.is_ascii()) {
            c.insert("text:non-ascii".into());
        }
        if texts.iter().any(String::is_empty) {
            c.insert("text:empty-string".into());
        }
        let roundtrip_ok = l.to_bytes().is_ok_and(|w| w == bytes);
        if !roundtrip_ok {
            c.insert("roundtrip:differs".into());
        }
        let tv = json!(texts);
        with_file_hash(
            json!({"coverage": c, "strings": texts.len(), "texts_hash": json_hash(&tv),
                   "roundtrip_ok": roundtrip_ok}),
            bytes,
        )
    }
}

#[test]
fn enginetext_loch_matches_spec() {
    formatkit_corpus_test::run_dir("enginetext-loch", &LochSubject);
}

struct RtxSubject;

impl Digest for RtxSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let t = nds_enginetext::rtx::Rtx::parse(bytes).map_err(|e| malformed("rtx", e))?;
        let rt = t.to_bytes().map_err(|e| malformed("rtx write", e))? == bytes;
        let mut c = BTreeSet::new();
        let texts = t.texts();
        if texts.iter().any(|s| s.is_empty()) {
            c.insert("string:empty".to_string());
        }
        if texts.iter().any(|s| !s.is_ascii()) {
            c.insert("string:non-ascii".to_string());
        }
        if texts.iter().any(|s| s.contains('%')) {
            c.insert("string:format-spec".to_string());
        }
        if t.strings.iter().any(|s| s.flags != 0) {
            c.insert("flags:set".to_string());
        }
        c.insert(
            if rt {
                "roundtrip:exact"
            } else {
                "roundtrip:differs"
            }
            .to_string(),
        );
        with_file_hash(
            json!({
                "coverage": c,
                "roundtrip_ok": rt,
                "version": t.version,
                "strings": texts.len(),
                "text_hash": hash_bytes(texts.join("\n").as_bytes()),
            }),
            bytes,
        )
    }
}

#[test]
fn enginetext_rtx_matches_spec() {
    formatkit_corpus_test::run_dir("enginetext-rtx", &RtxSubject);
}
