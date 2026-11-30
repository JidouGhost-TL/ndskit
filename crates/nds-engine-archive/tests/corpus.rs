//! Golden-corpus tests over engine archives (see `CONVENTIONS.md`, "Corpus tests").
//!
//! - `engine-arch`: one `ARCH` archive (either layout) per sample. The digest records
//!   the layout, every member's name, stored size, codec and a hash of its decoded
//!   bytes (which a mislocated member would not reproduce), whether the archive writes
//!   back byte-identically, and whether a rebuild that grows the first member keeps
//!   every other member unchanged.
//!
//! - `engine-kaph`: one `KAPH` pack per sample: layout, members (slot name, size,
//!   hash, signature), byte-identical write, and a grown-member rebuild.
//! - `engine-xapa`: one `XapA` archive per sample: per member tag, name, codec, a hash
//!   of the decoded bytes, whether the shipped LZSS encoder reproduces the stored
//!   member, byte-identical write, and a grown-member rebuild.
//! - `engine-rev`: `.REV` chunk files; `engine-soundlist`: sound bind lists; `engine-smdl`,
//!   `engine-sedl`: sequence files; `engine-cellref`: CELL files; `engine-bnxl`: layout
//!   tables; `engine-link`: LINK block archives (see the digests below).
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

struct KaphDigest;

impl Digest for KaphDigest {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_archive::kaph::Kaph;
        let a = Kaph::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("layout:{}", a.layout()));
        let members = members_json_plain(&a.members(), &mut coverage);
        let roundtrip_ok = a.to_bytes() == bytes;
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let mut g = a.clone();
        match &mut g {
            Kaph::Sized(s) => {
                if let Some(d) = s.slots.iter_mut().find(|d| !d.is_empty()) {
                    d.extend_from_slice(&[9; 7]);
                }
            }
            Kaph::Indexed(x) => {
                if let Some(d) = x.slots.iter_mut().flatten().flatten().next() {
                    d.extend_from_slice(&[9; 7]);
                }
            }
        }
        let grow_ok = Kaph::parse(&g.to_bytes()).is_ok_and(|b| {
            let (o, n) = (a.members(), b.members());
            o.len() == n.len() && o.iter().zip(&n).skip(1).all(|(x, y)| x.stored == y.stored)
        });
        if !grow_ok {
            coverage.insert("repack:disturbs-members".into());
        }
        with_file_hash(
            json!({"coverage": coverage, "layout": a.layout(), "members": members,
                   "roundtrip_ok": roundtrip_ok, "grow_keeps_others": grow_ok}),
            bytes,
        )
    }
}

fn members_json_plain(ms: &[Member], coverage: &mut BTreeSet<String>) -> Vec<Value> {
    ms.iter()
        .map(|m| {
            coverage.insert(format!("member:{}", inner_sig(&m.stored)));
            json!({"index": m.index, "name": m.name, "stored_len": m.stored.len(),
                   "hash": hash_bytes(&m.stored)})
        })
        .collect()
}

struct XapaDigest;

impl Digest for XapaDigest {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_archive::xapa::{decode_entry, Xapa};
        let a = Xapa::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!(
            "names:{}",
            if a.named { "present" } else { "absent" }
        ));
        let mut members = Vec::new();
        let mut identical = true;
        for e in &a.entries {
            let out = decode_entry(e).map_err(|x| malformed("member", x))?;
            let codec = if e.tag[3] == b'2' { "xap-lz" } else { "stored" };
            coverage.insert(format!("codec:{codec}"));
            if codec == "xap-lz" {
                let again = nds_engine_codec::xap_lz::encode_member(&out);
                identical &= again == e.stored;
            }
            if inner_sig(&out) == "XapA" {
                coverage.insert("member:nested-xapa".into());
            }
            members.push(
                json!({"tag": String::from_utf8_lossy(&e.tag), "name": e.name,
                "stored_len": e.stored.len(), "decoded_size": e.decoded_size,
                "decoded": hash_bytes(&out), "signature": inner_sig(&out)}),
            );
        }
        coverage.insert(
            if identical {
                "reencode:identical"
            } else {
                "reencode:equivalent"
            }
            .into(),
        );
        let roundtrip_ok = a.to_bytes() == bytes;
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let mut g = a.clone();
        let grown = g.entries.iter().position(|e| e.tag[3] == b'0');
        if let Some(k) = grown {
            g.entries[k].stored.extend_from_slice(&[7; 5]);
            g.entries[k].decoded_size += 5;
        }
        let grow_ok = Xapa::parse(&g.to_bytes()).is_ok_and(|b| {
            b.entries.len() == a.entries.len()
                && a.entries
                    .iter()
                    .zip(&b.entries)
                    .enumerate()
                    .all(|(k, (x, y))| Some(k) == grown || x == y)
        });
        if !grow_ok {
            coverage.insert("repack:disturbs-members".into());
        }
        with_file_hash(
            json!({"coverage": coverage, "named": a.named, "members": members,
                   "reencode_identical": identical, "roundtrip_ok": roundtrip_ok,
                   "grow_keeps_others": grow_ok}),
            bytes,
        )
    }
}

#[test]
fn engine_kaph() {
    formatkit_corpus_test::run_dir("engine-kaph", &KaphDigest);
}

#[test]
fn engine_xapa() {
    formatkit_corpus_test::run_dir("engine-xapa", &XapaDigest);
}

/// `engine-rev`: one `.REV` chunk file per sample: header kind, family and name, every
/// chunk's tag, size and payload hash, the unread tail, byte-identical write, and a
/// rebuild that grows the first chunk and keeps every other chunk unchanged.
struct RevDigest;

impl Digest for RevDigest {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_archive::rev::Rev;
        let r = Rev::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("family:{}", r.family));
        coverage.insert(format!("kind:{}", r.kind));
        if !r.tail.is_empty() {
            coverage.insert("framing:tail".into());
        }
        let chunks: Vec<Value> = r
            .chunks
            .iter()
            .map(|c| {
                coverage.insert(format!("chunk:{}", inner_sig(&c.tag)));
                if c.payload.len() % 4 != 0 {
                    coverage.insert("chunk:padded".into());
                }
                json!({"tag": inner_sig(&c.tag), "size": c.payload.len(), "hash": hash_bytes(&c.payload)})
            })
            .collect();
        let written = r.to_bytes().map_err(|e| malformed("write", e))?;
        let roundtrip_ok = written == bytes;
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let mut g = r.clone();
        g.chunks[0].payload.extend_from_slice(&[9; 7]);
        let grow_ok = g
            .to_bytes()
            .ok()
            .and_then(|b| Rev::parse(&b).ok())
            .is_some_and(|n| {
                n.chunks.len() == r.chunks.len()
                    && n.chunks.iter().zip(&r.chunks).skip(1).all(|(x, y)| x == y)
            });
        if !grow_ok {
            coverage.insert("repack:disturbs-chunks".into());
        }
        with_file_hash(
            json!({"coverage": coverage, "kind": r.kind, "family": r.family, "name": r.name_str(),
                   "chunks": chunks, "tail": hash_bytes(&r.tail), "roundtrip_ok": roundtrip_ok,
                   "grow_keeps_others": grow_ok}),
            bytes,
        )
    }
}

#[test]
fn engine_rev() {
    formatkit_corpus_test::run_dir("engine-rev", &RevDigest);
}

/// `engine-soundlist`: one sound bind list per sample: the three id lists (count and
/// hash) and byte-identical write.
struct SoundListDigest;

impl Digest for SoundListDigest {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_archive::soundlist::SoundList;
        let s = SoundList::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let lists: Vec<Value> = [("waves", &s.waves), ("banks", &s.banks), ("seqs", &s.seqs)]
            .iter()
            .map(|(n, ids)| {
                coverage.insert(format!(
                    "{n}:{}",
                    if ids.is_empty() { "empty" } else { "ids" }
                ));
                let raw: Vec<u8> = ids.iter().flat_map(|x| x.to_le_bytes()).collect();
                json!({"list": n, "count": ids.len(), "hash": hash_bytes(&raw)})
            })
            .collect();
        if s.waves == s.banks {
            coverage.insert("banks:same-as-waves".into());
        }
        let roundtrip_ok = s.to_bytes().is_ok_and(|w| w == bytes);
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        with_file_hash(
            json!({"coverage": coverage, "lists": lists, "roundtrip_ok": roundtrip_ok}),
            bytes,
        )
    }
}

#[test]
fn engine_soundlist() {
    formatkit_corpus_test::run_dir("engine-soundlist", &SoundListDigest);
}

/// `engine-sdat-record-pack`: one `SDAT`-signed record pack per sample: record count,
/// id/kind/size table and payload hashes, byte-identical write.
struct SpotDataDigest;

impl Digest for SpotDataDigest {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_archive::spotdata::SpotData;
        let s = SpotData::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let mut table = Vec::new();
        let mut payloads = Vec::new();
        for r in &s.records {
            table.extend_from_slice(&r.id.to_le_bytes());
            table.extend_from_slice(&r.kind.to_le_bytes());
            table.extend_from_slice(&(r.payload.len() as u32).to_le_bytes());
            payloads.extend_from_slice(&r.payload);
        }
        let kinds: BTreeSet<u16> = s.records.iter().map(|r| r.kind).collect();
        coverage.insert(format!("version:{}", s.version));
        coverage.insert(format!("index-padding:{}", s.index_padding));
        let roundtrip_ok = s.to_bytes().is_ok_and(|w| w == bytes);
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        with_file_hash(
            json!({"coverage": coverage, "records": s.records.len(), "kinds": kinds.len(),
                   "table_hash": hash_bytes(&table), "payload_hash": hash_bytes(&payloads),
                   "roundtrip_ok": roundtrip_ok}),
            bytes,
        )
    }
}

#[test]
fn engine_sdat_record_pack() {
    formatkit_corpus_test::run_dir("engine-sdat-record-pack", &SpotDataDigest);
}

/// `engine-swdl`: one `swdl` sound bank per sample: bank id, mode, slot counts, every
/// chunk's tag, size and payload hash, byte-identical write, and a rebuild that grows the
/// first chunk and keeps every other chunk unchanged.
struct SwdlDigest;

impl Digest for SwdlDigest {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_archive::swdl::Swdl;
        let s = Swdl::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("mode:{}", s.mode()));
        let mut tags = Vec::new();
        let chunks: Vec<Value> = s
            .chunks
            .iter()
            .map(|c| {
                tags.push(inner_sig(&c.tag));
                if c.pad.iter().any(|&b| b != 0) {
                    coverage.insert("pad:stale".into());
                }
                json!({"tag": inner_sig(&c.tag), "size": c.payload.len(), "hash": hash_bytes(&c.payload)})
            })
            .collect();
        coverage.insert(format!("chunks:{}", tags.join("+")));
        let written = s.to_bytes().map_err(|e| malformed("write", e))?;
        let roundtrip_ok = written == bytes;
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let mut g = s.clone();
        g.chunks[0].payload.extend_from_slice(&[0; 16]);
        let grow_ok = g
            .to_bytes()
            .ok()
            .and_then(|b| Swdl::parse(&b).ok())
            .is_some_and(|n| n.chunks.iter().zip(&s.chunks).skip(1).all(|(x, y)| x == y));
        if !grow_ok {
            coverage.insert("repack:disturbs-chunks".into());
        }
        with_file_hash(
            json!({"coverage": coverage, "id": s.id, "mode": s.mode(), "waves": s.wave_slots(),
                   "programs": s.program_slots(), "name": s.name(), "chunks": chunks,
                   "roundtrip_ok": roundtrip_ok, "grow_keeps_others": grow_ok}),
            bytes,
        )
    }
}

#[test]
fn engine_swdl() {
    formatkit_corpus_test::run_dir("engine-swdl", &SwdlDigest);
}

fn chunk_table(cs: &[nds_engine_archive::swdl::Chunk]) -> Vec<Value> {
    cs.iter()
        .map(|c| json!({"tag": String::from_utf8_lossy(&c.tag), "size": c.payload.len(), "hash": hash_bytes(&c.payload)}))
        .collect()
}

/// `engine-smdl`: one `smdl` song per sample: id, song number, the chunk table (tag,
/// size, payload hash) and byte-identical write.
struct SmdlDigest;

impl Digest for SmdlDigest {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_archive::smd::Smdl;
        let s = Smdl::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        for c in &s.chunks {
            coverage.insert(format!("chunk:{}", String::from_utf8_lossy(&c.tag).trim()));
        }
        if s.chunks.iter().any(|c| c.pad.iter().any(|&b| b != 0)) {
            coverage.insert("pad:nonzero".into());
        }
        let roundtrip_ok = s.to_bytes().is_ok_and(|w| w == bytes);
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        with_file_hash(
            json!({"coverage": coverage, "id": s.id, "name": s.name(), "song": s.song_number(),
                   "chunks": chunk_table(&s.chunks), "roundtrip_ok": roundtrip_ok}),
            bytes,
        )
    }
}

#[test]
fn engine_smdl() {
    formatkit_corpus_test::run_dir("engine-smdl", &SmdlDigest);
}

/// `engine-sedl`: one `sedl` file per sample: id, slot table, per-track chunk tables,
/// tail length and byte-identical write.
struct SedlDigest;

impl Digest for SedlDigest {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_archive::smd::Sedl;
        let s = Sedl::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(
            if s.slots.iter().all(|&x| x) {
                "slots:full"
            } else {
                "slots:sparse"
            }
            .into(),
        );
        coverage.insert(format!("gap:{}", s.gap.len() % 2));
        if !s.tail.is_empty() {
            coverage.insert("tail".into());
        }
        let file_chunks = s.chunks.as_ref().map(|c| {
            coverage.insert("layout:chunk-list".into());
            json!({"seq": c.seq, "chunks": chunk_table(&c.chunks)})
        });
        let roundtrip_ok = s.to_bytes().is_ok_and(|w| w == bytes);
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        let tracks: Vec<Value> = s
            .tracks
            .iter()
            .map(|t| json!({"header": hash_bytes(&t.header), "chunks": chunk_table(&t.chunks)}))
            .collect();
        let mut v = json!({"coverage": coverage, "id": s.id, "name": s.name(), "slots": s.slots,
                   "tracks": tracks, "tail": s.tail.len(), "roundtrip_ok": roundtrip_ok});
        if let Some(fc) = file_chunks {
            v["file_chunks"] = fc;
        }
        with_file_hash(v, bytes)
    }
}

#[test]
fn engine_sedl() {
    formatkit_corpus_test::run_dir("engine-sedl", &SedlDigest);
}

/// `engine-cellref`: one `CELL` file per sample, either layout: the manifest's names, or
/// each packed bank's tag, size and decoded hash; byte-identical write.
struct CellRefDigest;

impl Digest for CellRefDigest {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_archive::cellref::{CellPack, CellRef};
        let mut coverage: BTreeSet<String> = BTreeSet::new();
        let v = if let Ok(c) = CellRef::parse(bytes) {
            coverage.insert("layout:manifest".into());
            let ok = c.to_bytes().is_ok_and(|w| w == bytes);
            json!({"layout": "manifest", "flags": c.flags, "chars": String::from_utf8_lossy(&c.chars),
                   "palette": String::from_utf8_lossy(&c.palette), "roundtrip_ok": ok})
        } else {
            let p = CellPack::parse(bytes).map_err(|e| malformed("parse", e))?;
            coverage.insert("layout:pack".into());
            if p.blocks.len() > 2 {
                coverage.insert("blocks:many".into());
            }
            let blocks: Vec<Value> = p
                .blocks
                .iter()
                .map(|b| {
                    let d = nds_compress::decode(&b.stream, b.decoded_size as usize)
                        .map(|o| hash_bytes(&o.bytes))
                        .unwrap_or_else(|_| "undecodable".into());
                    json!({"tag": String::from_utf8_lossy(&b.tag), "decoded_size": b.decoded_size, "decoded": d})
                })
                .collect();
            json!({"layout": "pack", "blocks": blocks, "roundtrip_ok": p.to_bytes() == bytes})
        };
        let mut v = v;
        v["coverage"] = json!(coverage);
        with_file_hash(v, bytes)
    }
}

#[test]
fn engine_cellref() {
    formatkit_corpus_test::run_dir("engine-cellref", &CellRefDigest);
}

/// `engine-bnxl`: one layout table per sample: kind, stride, record hash, labels and
/// byte-identical write.
struct BnxlDigest;

impl Digest for BnxlDigest {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_archive::bnxl::LayoutTable;
        let t = LayoutTable::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("{}:{}", t.kind.name(), t.stride));
        if !t.pool.is_empty() {
            coverage.insert("pool".into());
        }
        let ok = t.to_bytes().is_ok_and(|w| w == bytes);
        let recs: Vec<u8> = t.records.concat();
        with_file_hash(
            json!({"coverage": coverage, "kind": t.kind.name(), "stride": t.stride,
                   "records": t.records.len(), "records_hash": hash_bytes(&recs),
                   "labels": t.labels(), "roundtrip_ok": ok}),
            bytes,
        )
    }
}

#[test]
fn engine_bnxl() {
    formatkit_corpus_test::run_dir("engine-bnxl", &BnxlDigest);
}

/// `engine-link`: one `LINK` block archive per sample: block size, table, members
/// (index, size, hash, signature) and byte-identical write.
struct LinkDigest;

impl Digest for LinkDigest {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_archive::link::Link;
        let a = Link::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("block-size:{:#x}", a.block_size));
        if a.entries.iter().any(|e| e.size == 0) {
            coverage.insert("member:empty-slot".into());
        }
        let members = members_json_plain(&a.members(), &mut coverage);
        let roundtrip_ok = a.to_bytes() == bytes;
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        with_file_hash(
            json!({"coverage": coverage, "block_size": a.block_size, "reserved": a.reserved,
                   "entries": a.entries.iter().map(|e| [e.block, e.size]).collect::<Vec<_>>(),
                   "members": members, "roundtrip_ok": roundtrip_ok}),
            bytes,
        )
    }
}

#[test]
fn engine_link() {
    formatkit_corpus_test::run_dir("engine-link", &LinkDigest);
}
