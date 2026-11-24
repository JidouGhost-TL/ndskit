//! Golden-corpus tests over engine archives (see `CONVENTIONS.md`, "Corpus tests").
//!
//! - `engine-arch`: one `ARCH` archive (either layout) per sample. The digest records
//!   the layout, every member's name, stored size, codec and a hash of its decoded
//!   bytes (which a mislocated member would not reproduce), whether the archive writes
//!   back byte-identically, and whether a rebuild that grows the first member keeps
//!   every other member unchanged.
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use nds_engine_archive::arch::{decode_member, Arch, Slot};
use nds_engine_archive::Member;
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn inner_sig(d: &[u8]) -> String {
    match d.get(..4) {
        Some(m) if m.iter().all(|c| (0x20..0x7F).contains(c)) => {
            String::from_utf8_lossy(m).into_owned()
        }
        _ => "bin".into(),
    }
}

fn members_json(
    ms: &[Member],
    coverage: &mut BTreeSet<String>,
) -> formatkit_core::Result<Vec<Value>> {
    ms.iter()
        .map(|m| {
            let out = decode_member(m).map_err(|e| malformed("member", e))?;
            coverage.insert(format!("codec:{}", m.codec.unwrap_or("stored")));
            Ok(json!({
                "index": m.index,
                "name": m.name,
                "stored_len": m.stored.len(),
                "codec": m.codec,
                "decoded": hash_bytes(&out),
                "signature": inner_sig(&out),
            }))
        })
        .collect()
}

/// Grow the first member by 5 bytes, rebuild, re-parse: every other member's stored
/// bytes must be unchanged.
fn grow_keeps_others(a: &Arch) -> bool {
    let mut b = a.clone();
    match &mut b {
        Arch::Flat(f) => match f.slots.iter_mut().find(|s| matches!(s, Slot::Data(_))) {
            Some(Slot::Data(d)) => d.extend_from_slice(&[1, 2, 3, 4, 5]),
            _ => return true,
        },
        Arch::Indexed(x) => match x.entries.first_mut() {
            Some(e) => e.name.push_str("_grown"),
            None => return true,
        },
    }
    let Ok(again) = Arch::parse(&b.to_bytes()) else {
        return false;
    };
    let (old, new) = (a.members(), again.members());
    old.len() == new.len()
        && old
            .iter()
            .zip(&new)
            .skip(1)
            .all(|(x, y)| x.stored == y.stored && x.name == y.name)
}

struct ArchDigest;

impl Digest for ArchDigest {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let a = Arch::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("layout:{}", a.layout()));
        let ms = a.members();
        if let Arch::Flat(f) = &a {
            if f.slots.iter().any(|s| matches!(s, Slot::Empty)) {
                coverage.insert("slots:empty".into());
            }
        }
        let members = members_json(&ms, &mut coverage)?;
        let roundtrip_ok = a.to_bytes() == bytes;
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let grow_ok = grow_keeps_others(&a);
        if !grow_ok {
            coverage.insert("repack:disturbs-members".into());
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "layout": a.layout(),
                "members": members,
                "roundtrip_ok": roundtrip_ok,
                "grow_keeps_others": grow_ok,
            }),
            bytes,
        )
    }
}

#[test]
fn engine_arch() {
    formatkit_corpus_test::run_dir("engine-arch", &ArchDigest);
}
