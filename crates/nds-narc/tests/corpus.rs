//! Golden-corpus tests over real NARC archives (see `CONVENTIONS.md`, "Corpus tests").
//!
//! - `nitro-narc`: one uncompressed archive per sample.
//! - `nitro-narc-blz`: one archive stored with backward (BLZ) compression; the digest
//!   decodes it first and then digests the archive inside.
//!
//! The archive digest records the header fields, member names and sizes, the
//! name-table layout, framing slack, the detected canonical layout and whether an
//! unmodified repack reproduces it, whether a repack that grows file 0 keeps every
//! other file and name, and whether the archive writes back byte-identically. Skips
//! unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{archive_digest, hash_bytes, with_file_hash, Args, Digest};
use nds_compress::{backward, DEFAULT_MAX_OUTPUT};
use nds_narc::{NameTableLayout, Narc, Repacker, TailPolicy};
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn narc_json(data: &[u8], coverage: &mut BTreeSet<String>) -> formatkit_core::Result<Value> {
    let narc = Narc::parse(data).map_err(|e| malformed("parse", e))?;
    let out = narc.to_bytes().map_err(|e| malformed("write", e))?;
    let roundtrip_ok = out == data;
    if !roundtrip_ok {
        coverage.insert("roundtrip:differs".into());
    }
    coverage.insert(format!("byte-order:{:#06x}", narc.byte_order));
    coverage.insert(
        if narc.has_names() {
            "names:present"
        } else {
            "names:absent"
        }
        .into(),
    );
    if narc.is_empty() {
        coverage.insert("archive:empty".into());
    }
    if let NameTableLayout::Raw(_) = narc.fnt_layout {
        coverage.insert("name-table:non-canonical".into());
    }
    if !narc.header_extension.is_empty() {
        coverage.insert("header:extension".into());
    }
    if narc.fat_reserved != 0 {
        coverage.insert("fat:reserved-nonzero".into());
    }
    if !narc.trailing.is_empty() {
        coverage.insert("framing:trailing".into());
    }
    if !narc.slack.is_empty() {
        coverage.insert("framing:slack".into());
    }
    if narc.dirs().len() > 1 {
        coverage.insert("names:subdirectories".into());
    }

    let mut paths_ok = true;
    for m in narc.members() {
        if narc.extract_path(m.id).is_err() {
            paths_ok = false;
        }
    }
    if !paths_ok {
        coverage.insert("extract-path:refused".into());
    }

    let (layout, repack_identical) = match narc.detect_layout() {
        Some(l) => {
            coverage.insert(format!("layout:align-{}", l.alignment));
            coverage.insert(format!("layout:padding-{:#04x}", l.padding));
            coverage.insert(format!(
                "layout:tail-{}",
                match l.tail {
                    TailPolicy::Aligned => "aligned",
                    TailPolicy::Unpadded => "unpadded",
                }
            ));
            let rebuilt = Repacker::new(&narc)
                .build()
                .and_then(|n| n.to_bytes())
                .map_err(|e| malformed("repack", e))?;
            let identical = rebuilt == data;
            if !identical {
                coverage.insert("repack:differs".into());
            }
            (
                json!({
                    "alignment": l.alignment,
                    "padding": l.padding,
                    "tail": format!("{:?}", l.tail),
                    "byte_order": l.byte_order,
                }),
                Some(identical),
            )
        }
        None => {
            coverage.insert("layout:not-canonical".into());
            (Value::Null, None)
        }
    };

    let grown_keeps_others = if narc.is_empty() {
        None
    } else {
        let file0 = narc
            .file(0)
            .ok_or_else(|| malformed("member", "file 0 missing"))?;
        let mut grown = file0.to_vec();
        grown.extend_from_slice(&[0x5A; 5]);
        let mut r = Repacker::new(&narc);
        r.replace(0, grown.clone())
            .map_err(|e| malformed("grow", e))?;
        let m = r.build().map_err(|e| malformed("grown repack", e))?;
        let n = narc.len() as u16;
        Some(
            m.file(0) == Some(&grown[..])
                && (1..n).all(|id| m.file(id) == narc.file(id))
                && (0..n).all(|id| m.path(id) == narc.path(id)),
        )
    };
    if grown_keeps_others == Some(false) {
        coverage.insert("grow:disturbs-others".into());
    }

    let names: Vec<String> = narc
        .members()
        .map(|m| m.path.map_or_else(|| format!("#{}", m.id), str::to_owned))
        .collect();
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let sizes: Vec<u64> = narc.members().map(|m| m.data.len() as u64).collect();
    let mut image = formatkit_corpus_test::HashStream::new();
    for m in narc.members() {
        image.update(m.data);
    }
    Ok(json!({
        "roundtrip_ok": roundtrip_ok,
        "byte_order": narc.byte_order,
        "version": narc.version,
        "files": narc.len(),
        "dirs": narc.dirs().len(),
        "members": archive_digest(&name_refs, &sizes),
        "members_content_hash": image.finish(),
        "slack": narc.slack.len(),
        "trailing": narc.trailing.len(),
        "extract_paths_ok": paths_ok,
        "layout": layout,
        "unmodified_repack_identical": repack_identical,
        "grown_repack_keeps_others": grown_keeps_others,
    }))
}

fn with_coverage(
    mut v: Value,
    coverage: BTreeSet<String>,
    bytes: &[u8],
) -> formatkit_core::Result<Value> {
    v["coverage"] = json!(coverage);
    with_file_hash(v, bytes)
}

struct NarcSubject;

impl Digest for NarcSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let mut coverage = BTreeSet::new();
        let v = narc_json(bytes, &mut coverage)?;
        with_coverage(v, coverage, bytes)
    }
}

struct NarcBlzSubject;

impl Digest for NarcBlzSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let decoded =
            backward::decode(bytes, DEFAULT_MAX_OUTPUT).map_err(|e| malformed("backward", e))?;
        let footer = backward::Footer::parse(bytes).map_err(|e| malformed("footer", e))?;
        let mut coverage = BTreeSet::from(["compression:backward".to_owned()]);
        let mut v = narc_json(&decoded, &mut coverage)?;
        v["decoded_len"] = json!(decoded.len());
        v["decoded_hash"] = json!(hash_bytes(&decoded));
        v["footer_hash"] = json!(hash_bytes(&footer.to_bytes()));
        with_coverage(v, coverage, bytes)
    }
}

#[test]
fn nitro_narc_matches_spec() {
    formatkit_corpus_test::run_dir("nitro-narc", &NarcSubject);
}

#[test]
fn nitro_narc_blz_matches_spec() {
    formatkit_corpus_test::run_dir("nitro-narc-blz", &NarcBlzSubject);
}
