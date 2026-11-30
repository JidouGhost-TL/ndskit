//! Golden-corpus tests over real text resources (see `CONVENTIONS.md`, "Corpus tests").
//!
//! - `text-mesgbmg1`: MessageEditor `MESGbmg1` files. The digest records the block
//!   structure, charset and byte order, message and tag statistics with content hashes
//!   of the decoded messages and STR1 strings, the byte-identical rewrite, escaped-text,
//!   per-message re-encode, JSON and PO export/import round trips, the edit-and-relayout
//!   check, and whether the converter relayout reproduces the stored pool.
//! - `text-strl`, `text-gnal`: engine string tables; parsed records and the rewrite.
//! - `text-offset-table`: files where an offset-table layout is detected; the layout,
//!   the rewrite, an unchanged relayout and an edit.
//!
//! Message text never appears in a digest, only hashes of it. Skips unless
//! `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::{BTreeMap, BTreeSet};

use formatkit_corpus_test::{with_file_hash, Args, Digest, HashStream};
use nds_text::bmg::Block;
use nds_text::offtab::OffsetTable;
use nds_text::{export, Bmg, Message, Segment, TextEncoding};
use serde_json::json;

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

/// Message statistics: segment kinds, tag histogram, and a hash of the escaped forms.
#[derive(Default)]
struct MessageStats {
    messages: usize,
    text_runs: usize,
    raw_runs: usize,
    tags: BTreeMap<String, usize>,
    hash: HashStream,
}

impl MessageStats {
    fn add(&mut self, m: &Message) {
        self.messages += 1;
        for s in &m.segments {
            match s {
                Segment::Text(_) => self.text_runs += 1,
                Segment::Raw(_) => self.raw_runs += 1,
                Segment::Tag(t) => {
                    *self
                        .tags
                        .entry(format!("{:02x}:{:04x}", t.group, t.number))
                        .or_default() += 1
                }
            }
        }
        self.hash.update(m.to_escaped().as_bytes());
        self.hash.update(&[0]);
    }

    fn atoms(&self, coverage: &mut BTreeSet<String>) {
        if self.raw_runs > 0 {
            coverage.insert("segments:raw".into());
        }
        if self.tags.keys().any(|k| k.starts_with("ff:")) {
            coverage.insert("tags:system".into());
        }
        if self.tags.keys().any(|k| !k.starts_with("ff:")) {
            coverage.insert("tags:user".into());
        }
        if self.messages == 0 {
            coverage.insert("messages:none".into());
        }
    }

    fn finish(self) -> serde_json::Value {
        json!({
            "messages": self.messages,
            "text_runs": self.text_runs,
            "raw_runs": self.raw_runs,
            "tags": self.tags,
            "escaped_hash": self.hash.finish(),
        })
    }
}

fn encoding_name(e: TextEncoding) -> &'static str {
    e.name()
}

struct BmgSubject;

impl BmgSubject {
    /// Fill every PO `msgstr` with its `msgid`; importing that must change nothing.
    fn filled_po(po: &str) -> String {
        let mut filled = String::new();
        let mut last_id = String::new();
        for line in po.lines() {
            if let Some(r) = line.strip_prefix("msgid ") {
                last_id = r.to_string();
            }
            if line == "msgstr \"\"" && last_id != "\"\"" {
                filled.push_str(&format!("msgstr {last_id}\n"));
            } else {
                filled.push_str(line);
                filled.push('\n');
            }
        }
        filled
    }

    /// Append to message 0 and every STR1 string through JSON, relayout and re-parse:
    /// the edits must land and no other message may change.
    fn edit_ok(b: &Bmg, j: &serde_json::Value, msgs: &[Message]) -> formatkit_core::Result<bool> {
        let mut c = b.clone();
        let mut j = j.clone();
        if let Some(m) = j["messages"].get_mut(0) {
            let t = format!("{}Edit", m["text"].as_str().unwrap_or(""));
            m["text"] = json!(t);
        }
        for s in j["strings"].as_array_mut().into_iter().flatten() {
            let t = format!("{}X", s["text"].as_str().unwrap_or(""));
            s["text"] = json!(t);
        }
        export::apply_json(&mut c, &j).map_err(|e| malformed("edit", e))?;
        let bytes = c.to_bytes().map_err(|e| malformed("edit write", e))?;
        let r = Bmg::parse(&bytes).map_err(|e| malformed("edited parse", e))?;
        let rm = r.messages().map_err(|e| malformed("edited messages", e))?;
        let pool = r.string_pool().map_err(|e| malformed("edited STR1", e))?;
        Ok((rm.is_empty() || rm[0].to_escaped().ends_with("Edit"))
            && (rm.len() <= 1 || rm[1..] == msgs[1..])
            && pool.iter().all(|(_, s)| s.plain().ends_with('X')))
    }
}

impl Digest for BmgSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let b = Bmg::parse(bytes).map_err(|e| malformed("parse", e))?;
        let roundtrip_ok = b.to_bytes().map_err(|e| malformed("write", e))? == bytes;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("charset:{}", b.charset.name()));
        coverage.insert(format!(
            "endian:{}",
            if b.big_endian { "big" } else { "little" }
        ));
        let blocks: Vec<String> = b
            .blocks
            .iter()
            .map(|blk| String::from_utf8_lossy(&blk.kind()).into_owned())
            .collect();
        for k in &blocks {
            coverage.insert(format!("block:{k}"));
        }
        if let Some(info) = b.info() {
            coverage.insert(format!("inf1-entry-size:{}", info.entry_size));
        }
        if let Some(ids) = b.ids() {
            coverage.insert(format!("mid1-format:{}", ids.format));
        }
        if b.blocks
            .iter()
            .any(|blk| matches!(blk, Block::Unknown { .. }))
        {
            coverage.insert("block:unknown".into());
        }
        if b.declared_size as usize != bytes.len() {
            coverage.insert("header:size-differs".into());
        }
        if b.missing_tail > 0 {
            coverage.insert("framing:fli1-padding-not-stored".into());
        }
        if b.undeclared_blocks > 0 {
            coverage.insert("framing:block-count-exceeds-stored".into());
        }
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }

        let codec = b.codec().map_err(|e| malformed("codec", e))?;
        let msgs = b.messages().map_err(|e| malformed("messages", e))?;
        let mut stats = MessageStats::default();
        let (mut escaped_ok, mut reencode_ok) = (true, true);
        let pool = b.data().unwrap_or(&[]);
        let entries = b.info().map(|i| i.entries.as_slice()).unwrap_or(&[]);
        for (i, m) in msgs.iter().enumerate() {
            stats.add(m);
            let back =
                Message::from_escaped(&m.to_escaped()).map_err(|e| malformed("escaped", e))?;
            escaped_ok &= &back == m;
            let enc = codec
                .encode_terminated(&back)
                .map_err(|e| malformed("encode", e))?;
            let off = entries.get(i).map_or(0, |e| e.offset as usize);
            reencode_ok &= pool.get(off..off + enc.len()) == Some(&enc[..]);
        }
        stats.atoms(&mut coverage);
        let mut strings = MessageStats::default();
        for (_, s) in b.string_pool().map_err(|e| malformed("STR1", e))? {
            strings.add(&s);
        }
        let relayout_identical = b.canonical_data().map_err(|e| malformed("relayout", e))? == pool;
        coverage.insert(format!(
            "relayout:{}",
            if relayout_identical {
                "identical"
            } else {
                "custom"
            }
        ));

        let j = export::bmg_to_json(&b).map_err(|e| malformed("json", e))?;
        let mut c = b.clone();
        export::apply_json(&mut c, &j).map_err(|e| malformed("json import", e))?;
        let json_ok = c.to_bytes().map_err(|e| malformed("json write", e))? == bytes;
        let po = export::bmg_to_po(&b, "sample").map_err(|e| malformed("po", e))?;
        let mut c = b.clone();
        export::apply_po(&mut c, &Self::filled_po(&po)).map_err(|e| malformed("po import", e))?;
        let po_ok = c.to_bytes().map_err(|e| malformed("po write", e))? == bytes;
        let edit_ok = Self::edit_ok(&b, &j, &msgs)?;
        for (ok, what) in [
            (escaped_ok, "escaped"),
            (reencode_ok, "reencode"),
            (json_ok, "json"),
            (po_ok, "po"),
            (edit_ok, "edit"),
        ] {
            if !ok {
                coverage.insert(format!("{what}:differs"));
            }
        }

        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "charset": b.charset.name(),
                "big_endian": b.big_endian,
                "blocks": blocks,
                "declared_size": b.declared_size,
                "messages": stats.finish(),
                "strings": strings.finish(),
                "escaped_ok": escaped_ok,
                "reencode_ok": reencode_ok,
                "json_ok": json_ok,
                "po_ok": po_ok,
                "edit_ok": edit_ok,
                "relayout_identical": relayout_identical,
            }),
            bytes,
        )
    }
}

struct StrlSubject;

impl Digest for StrlSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let s = nds_text::strl::Strl::parse(bytes).map_err(|e| malformed("parse", e))?;
        let roundtrip_ok = s.to_bytes().map_err(|e| malformed("write", e))? == bytes;
        let mut coverage = BTreeSet::from(["layout:strl".to_owned()]);
        let mut stats = MessageStats::default();
        let mut ids = HashStream::new();
        for r in &s.records {
            stats.add(&r.text);
            ids.update(&r.id.to_le_bytes());
            ids.update(&r.extra.to_le_bytes());
        }
        stats.atoms(&mut coverage);
        if s.records.iter().any(|r| r.extra != 0) {
            coverage.insert("record:extra-nonzero".into());
        }
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "records": s.records.len(),
                "ids_hash": ids.finish(),
                "text": stats.finish(),
            }),
            bytes,
        )
    }
}

struct GnalSubject;

impl Digest for GnalSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let g = nds_text::gnal::Gnal::parse(bytes).map_err(|e| malformed("parse", e))?;
        let roundtrip_ok = g.to_bytes().map_err(|e| malformed("write", e))? == bytes;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("variant:{:?}", g.variant).to_lowercase());
        coverage.insert(format!("encoding:{}", encoding_name(g.encoding)));
        if !g.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        let mut stats = MessageStats::default();
        let mut ids = HashStream::new();
        let mut max_lines = 0usize;
        for e in &g.entries {
            ids.update(&e.id.to_le_bytes());
            max_lines = max_lines.max(e.lines.len());
            for l in &e.lines {
                stats.add(l);
            }
        }
        stats.atoms(&mut coverage);
        if max_lines > 1 {
            coverage.insert("entry:multi-line".into());
        }
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "variant": format!("{:?}", g.variant),
                "encoding": encoding_name(g.encoding),
                "entries": g.entries.len(),
                "ids_hash": ids.finish(),
                "text": stats.finish(),
            }),
            bytes,
        )
    }
}

struct OffsetTableSubject;

const DETECT_ENCODINGS: [TextEncoding; 4] = [
    TextEncoding::Utf8,
    TextEncoding::ShiftJis,
    TextEncoding::Utf16Le,
    TextEncoding::Cp1252,
];

impl Digest for OffsetTableSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        if nds_text::bmg::is_bmg(bytes)
            || nds_text::strl::is_strl(bytes)
            || nds_text::gnal::is_gnal(bytes)
        {
            return Err(malformed(
                "view",
                "a structured text format, not an offset table",
            ));
        }
        let t = OffsetTable::detect(bytes, &DETECT_ENCODINGS, 3)
            .ok_or_else(|| malformed("detect", "no offset-table layout"))?;
        let roundtrip_ok = t.to_bytes() == bytes;
        let strings = t.strings();
        let mut relaid = t.clone();
        relaid
            .set_strings(&strings)
            .map_err(|e| malformed("relayout", e))?;
        let relaid_bytes = relaid.to_bytes();
        let relayout_preserves = OffsetTable::parse(&relaid_bytes, &t.layout)
            .map_err(|e| malformed("relayout parse", e))?
            .strings()
            == strings;
        let relayout_identical = relaid_bytes == bytes;
        let mut edited = strings.clone();
        if let Some(first) = edited.iter_mut().find(|m| !m.plain().is_empty()) {
            *first = Message::from_escaped(&format!("{}+", first.to_escaped()))
                .map_err(|e| malformed("edit", e))?;
        }
        let mut e2 = t.clone();
        e2.set_strings(&edited).map_err(|e| malformed("edit", e))?;
        let edit_ok = OffsetTable::parse(&e2.to_bytes(), &t.layout)
            .map_err(|e| malformed("edit parse", e))?
            .strings()
            == edited;

        let l = &t.layout;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("base:{:?}", l.base).to_lowercase());
        coverage.insert(format!("width:{}", l.width));
        coverage.insert(format!("encoding:{}", encoding_name(l.encoding)));
        coverage.insert(
            if l.table == 0 {
                "header:none"
            } else {
                "header:present"
            }
            .into(),
        );
        for f in &l.fields {
            let name = format!("{f:?}");
            coverage.insert(format!(
                "field:{}",
                name.split([' ', '{']).next().unwrap_or("").to_lowercase()
            ));
        }
        coverage.insert(format!(
            "relayout:{}",
            if relayout_identical {
                "identical"
            } else {
                "custom"
            }
        ));
        for (ok, what) in [
            (roundtrip_ok, "roundtrip"),
            (relayout_preserves, "relayout-strings"),
            (edit_ok, "edit"),
        ] {
            if !ok {
                coverage.insert(format!("{what}:differs"));
            }
        }
        let mut stats = MessageStats::default();
        for s in &strings {
            stats.add(s);
        }
        stats.atoms(&mut coverage);
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "layout": {
                    "table": l.table,
                    "width": l.width,
                    "base": format!("{:?}", l.base),
                    "fields": l.fields.iter().map(|f| format!("{f:?}")).collect::<Vec<_>>(),
                    "encoding": encoding_name(l.encoding),
                },
                "entries": t.offsets.len(),
                "header_len": t.header.len(),
                "pool_len": t.pool.len(),
                "strings": stats.finish(),
                "relayout_identical": relayout_identical,
                "relayout_preserves_strings": relayout_preserves,
                "edit_ok": edit_ok,
            }),
            bytes,
        )
    }
}

/// `text-mesg-table`: one engine `MESG` message table per sample: entry IDs and flags,
/// message text and control-code counts (hashes), byte-identical write.
struct MesgTableSubject;

impl Digest for MesgTableSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        use nds_text::mesgtab::{MesgTable, Token};
        let t = MesgTable::parse(bytes).map_err(|e| malformed("parse", e))?;
        let roundtrip_ok = t.to_bytes().map_err(|e| malformed("write", e))? == bytes;
        let mut coverage = BTreeSet::new();
        let mut ids = HashStream::new();
        for e in &t.entries {
            ids.update(&e.id.to_le_bytes());
            ids.update(&e.flags.to_le_bytes());
            ids.update(&(e.message as u32).to_le_bytes());
        }
        let mut tags = std::collections::BTreeMap::<String, usize>::new();
        let mut text = HashStream::new();
        for m in &t.messages {
            for tok in m {
                if let Token::Control { tag, args } = tok {
                    *tags
                        .entry(format!("{tag:#06x}/{}", args.len()))
                        .or_default() += 1;
                }
            }
            text.update(MesgTable::message_text(m).as_bytes());
            text.update(b"\n");
        }
        coverage.insert(
            if t.entries.len() > 1 {
                "entries:many"
            } else {
                "entries:one"
            }
            .to_string(),
        );
        if t.entries.iter().enumerate().any(|(i, e)| e.message != i) {
            coverage.insert("order:by-id-not-offset".into());
        }
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "entries": t.entries.len(),
                "ids_hash": ids.finish(),
                "text_hash": text.finish(),
                "control_codes": tags,
            }),
            bytes,
        )
    }
}

#[test]
fn text_mesg_table_matches_spec() {
    formatkit_corpus_test::run_dir("text-mesg-table", &MesgTableSubject);
}

/// `text-fixed-records`: one fixed-width string-record file per sample: width, record
/// count, string hash, byte-identical write.
struct FixedRecordsSubject;

impl Digest for FixedRecordsSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        use nds_text::fixrec::FixedRecords;
        let t = FixedRecords::detect(bytes)
            .ok_or_else(|| malformed("detect", "not fixed-width string records"))?;
        let roundtrip_ok = t.to_bytes().map_err(|e| malformed("write", e))? == bytes;
        let mut h = HashStream::new();
        for r in &t.records {
            h.update(r.as_bytes());
            h.update(b"\0");
        }
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("width:{}", t.width));
        if !roundtrip_ok {
            coverage.insert("roundtrip:differs".into());
        }
        with_file_hash(
            json!({"coverage": coverage, "roundtrip_ok": roundtrip_ok, "width": t.width,
                   "records": t.records.len(), "strings_hash": h.finish()}),
            bytes,
        )
    }
}

#[test]
fn text_fixed_records_matches_spec() {
    formatkit_corpus_test::run_dir("text-fixed-records", &FixedRecordsSubject);
}

#[test]
fn text_mesgbmg1_matches_spec() {
    formatkit_corpus_test::run_dir("text-mesgbmg1", &BmgSubject);
}

#[test]
fn text_strl_matches_spec() {
    formatkit_corpus_test::run_dir("text-strl", &StrlSubject);
}

#[test]
fn text_gnal_matches_spec() {
    formatkit_corpus_test::run_dir("text-gnal", &GnalSubject);
}

#[test]
fn text_offset_table_matches_spec() {
    formatkit_corpus_test::run_dir("text-offset-table", &OffsetTableSubject);
}
