//! Golden-corpus tests over engine compression wrappers (see `CONVENTIONS.md`, "Corpus
//! tests").
//!
//! - `engine-1ozl`: one `1OZL` file per sample. The digest records the header, a hash
//!   of the decoded bytes, the decoded signature, and whether the canonical encoder's
//!   stream decodes back to the same bytes and whether it is byte-identical; coverage
//!   names the parse rules and stream shapes that encoding used (`parse:*`).
//!
//! - `engine-pack`: one `PACK` part per sample: header, a hash of the part's decoded
//!   bytes, and whether the shipped-rules LZ encoder reproduces the stored stream.
//! - `engine-rle`: one `RLE!` file per sample: per-block mode, sizes and decoded hash,
//!   the pad layout (`align:4` for the 4-byte block alignment), and whether the shipped
//!   encoder rebuilds the file byte for byte.
//! - `engine-lmpk`, `engine-lmp2`: one `LMPK` / `LMP2` wrapper per sample: header, a
//!   hash of the decoded payload and its signature; `LMPK` also records whether
//!   formatkit's zlib encoder decodes back (it is not the shipped encoder).
//!
//! - `engine-asba`: one `ASBASEFILE00` file per sample: stream tag, a hash of the
//!   decoded bytes, and whether the shipped-rules encoder reproduces the file.
//!
//! - `engine-1ozl-reencode`, `engine-asba-reencode`, `engine-pack-reencode`,
//!   `engine-rle-reencode`, `engine-lmpk-reencode`, `engine-lmp2-reencode`: one stored
//!   file per sample as a rebuild layer: a hash of the wrapper's own decoding, and what
//!   `layer::reproduce` makes of it: the shipped policy that re-encodes it byte for
//!   byte, or why it is carried as stored.
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

/// Printable 4-byte signature of decoded content, or `bin`.
fn inner_sig(d: &[u8]) -> String {
    match d.get(..4) {
        Some(m) if m.iter().all(|c| (0x20..0x7F).contains(c)) => {
            String::from_utf8_lossy(m).into_owned()
        }
        _ => "bin".into(),
    }
}

fn reencode_atom(coverage: &mut BTreeSet<String>, ok: bool, identical: bool) -> Value {
    coverage.insert(
        match (ok, identical) {
            (false, _) => "reencode:differs",
            (true, true) => "reencode:identical",
            (true, false) => "reencode:equivalent",
        }
        .into(),
    );
    json!({"decodes_back": ok, "identical": identical})
}

struct Lzo1;

impl Digest for Lzo1 {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_codec::lzo1::{decode, Lzo1File};
        let f = Lzo1File::parse(bytes).map_err(|e| malformed("parse", e))?;
        let out = f.decode().map_err(|e| malformed("decode", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!(
            "first-token:{}",
            if f.stream[0] >= 0x12 {
                "literal-run"
            } else {
                "other"
            }
        ));
        let (stream, trace) = nds_compress::lzo1x::encode_traced(&out);
        coverage.extend(trace.names().map(|n| format!("parse:{n}")));
        let again = Lzo1File {
            decoded_size: out.len() as u32,
            stream,
        }
        .to_bytes();
        let ok = decode(&again).map_err(|e| malformed("re-decode", e))? == out;
        let re = reencode_atom(&mut coverage, ok, again == bytes);
        if f.to_bytes() != bytes {
            coverage.insert("roundtrip:differs".into());
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "decoded_size": f.decoded_size,
                "stream_len": f.stream.len(),
                "decoded": hash_bytes(&out),
                "decoded_signature": inner_sig(&out),
                "reencode": re,
            }),
            bytes,
        )
    }
}

struct Pack;

impl Digest for Pack {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_codec::pack::PackFile;
        let f = PackFile::parse(bytes).map_err(|e| malformed("parse", e))?;
        let out = f.decode().map_err(|e| malformed("decode", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(
            match (f.more, f.part == f.total) {
                (true, _) => "part:continued",
                (false, true) => "part:whole",
                (false, false) => "part:last",
            }
            .into(),
        );
        coverage.insert(
            match f.zero_tail {
                0 => "tail:none",
                1..=3 => "tail:align-4",
                _ => "tail:zero-fill",
            }
            .into(),
        );
        if f.to_bytes() != bytes {
            coverage.insert("roundtrip:differs".into());
        }
        let mut again = PackFile::encode(&out).map_err(|e| malformed("encode", e))?;
        again.more = f.more;
        again.total = f.total;
        again.zero_tail = f.zero_tail;
        let ok = again.decode().map_err(|e| malformed("re-decode", e))? == out;
        let re = reencode_atom(&mut coverage, ok, again.to_bytes() == bytes);
        with_file_hash(
            json!({
                "coverage": coverage,
                "more": f.more,
                "part": f.part,
                "total": f.total,
                "stream_len": f.stream.len(),
                "zero_tail": f.zero_tail,
                "decoded": hash_bytes(&out),
                "decoded_signature": inner_sig(&out),
                "reencode": re,
            }),
            bytes,
        )
    }
}

struct Rle;

impl Digest for Rle {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_codec::rle::{Block, RleFile};
        let f = RleFile::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(
            if f.blocks.len() == 1 {
                "blocks:one"
            } else {
                "blocks:several"
            }
            .into(),
        );
        coverage.insert(format!("final-pad:{}", f.final_pad));
        if f.align != 2 {
            coverage.insert(format!("align:{}", f.align));
        }
        let mut blocks = Vec::new();
        let mut rebuilt = f.clone();
        for (b, r) in f.blocks.iter().zip(rebuilt.blocks.iter_mut()) {
            coverage.insert(format!("mode:{}", if b.mode == 0 { "byte" } else { "u16" }));
            let out = b.decode().map_err(|e| malformed("decode", e))?;
            *r = Block::encode(&out, b.mode).map_err(|e| malformed("encode", e))?;
            if r.stream.len() % 2 == 1 {
                coverage.insert("block:odd-length".into());
            }
            blocks.push(json!({"mode": b.mode, "size": b.size, "stream_len": b.stream.len(), "decoded": hash_bytes(&out)}));
        }
        if f.to_bytes() != bytes {
            coverage.insert("roundtrip:differs".into());
        }
        let ok = rebuilt
            .blocks
            .iter()
            .zip(&f.blocks)
            .all(|(a, b)| a.decode().ok() == b.decode().ok());
        let re = reencode_atom(&mut coverage, ok, rebuilt.to_bytes() == bytes);
        with_file_hash(
            json!({"coverage": coverage, "final_pad": f.final_pad, "blocks": blocks, "reencode": re}),
            bytes,
        )
    }
}

struct Lmp(nds_engine_codec::lmp::Kind);

impl Digest for Lmp {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_codec::lmp::{decode, Kind, LmpFile};
        if Kind::sniff(bytes) != Some(self.0) {
            return Err(malformed("magic", "outside this key"));
        }
        let f = LmpFile::parse(bytes).map_err(|e| malformed("parse", e))?;
        let out = f.decode().map_err(|e| malformed("decode", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!(
            "payload:{}",
            match inner_sig(&out).as_str() {
                "bin" => "bin",
                s if s.starts_with("<?") => "xml",
                _ => "tagged",
            }
        ));
        if f.to_bytes() != bytes {
            coverage.insert("roundtrip:differs".into());
        }
        let mut v = json!({
            "size": f.size,
            "stream_len": f.stream.len(),
            "decoded": hash_bytes(&out),
            "decoded_signature": inner_sig(&out),
        });
        match f.kind {
            Kind::Zlib => {
                coverage.insert(format!(
                    "zlib-header:{:02x}{:02x}",
                    f.stream[0], f.stream[1]
                ));
                let again = LmpFile::encode_zlib(&out).to_bytes();
                let ok = decode(&again).map_err(|e| malformed("re-decode", e))? == out;
                v["reencode"] = reencode_atom(&mut coverage, ok, again == bytes);
            }
            Kind::Lzma => {
                coverage.insert(format!("lzma-props:{:02x}", f.props));
                coverage.insert(format!("lzma-dictionary:{:#x}", f.dictionary));
                v["props"] = json!(f.props);
                v["dictionary"] = json!(f.dictionary);
            }
        }
        v["coverage"] = json!(coverage);
        with_file_hash(v, bytes)
    }
}

struct Asba;

impl Digest for Asba {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_codec::asba;
        let out = asba::decode(bytes).map_err(|e| malformed("decode", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("stream-tag:{:02x}", bytes[12]));
        coverage.insert(format!(
            "payload:{}",
            if inner_sig(&out) == "bin" {
                "bin"
            } else {
                "tagged"
            }
        ));
        let again = asba::encode(&out).map_err(|e| malformed("encode", e))?;
        let ok = asba::decode(&again).map_err(|e| malformed("re-decode", e))? == out;
        let re = reencode_atom(&mut coverage, ok, again == bytes);
        with_file_hash(
            json!({
                "coverage": coverage,
                "tag": bytes[12],
                "decoded": hash_bytes(&out),
                "decoded_signature": inner_sig(&out),
                "reencode": re,
            }),
            bytes,
        )
    }
}

/// One wrapper as a rebuild layer (see the module notes).
struct Reencode(&'static str);

impl Digest for Reencode {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_compress::reproduce::Outcome;
        use nds_engine_codec::layer;
        let out = layer::decode(self.0, bytes)
            .ok_or_else(|| malformed("layer", self.0))?
            .map_err(|e| malformed("decode", e))?;
        let mut coverage = BTreeSet::new();
        let (outcome, variant) = match layer::reproduce(self.0, bytes, &out) {
            Some(Outcome::Exact { bytes: b, variant }) => {
                if b != bytes {
                    return Err(malformed(
                        "reproduce",
                        "exact outcome differs from the input",
                    ));
                }
                coverage.insert(format!("policy:{variant}"));
                ("exact".to_string(), Some(variant))
            }
            Some(Outcome::PassThrough(p)) => (p.reason.name().to_string(), None),
            None => return Err(malformed("layer", self.0)),
        };
        coverage.insert(format!("outcome:{outcome}"));
        // The layout the re-encode keeps.
        match self.0 {
            "rle!" => {
                let f = nds_engine_codec::rle::RleFile::parse(bytes)
                    .map_err(|e| malformed("parse", e))?;
                coverage.insert(
                    if f.blocks.len() == 1 {
                        "blocks:one"
                    } else {
                        "blocks:several"
                    }
                    .into(),
                );
                for b in &f.blocks {
                    coverage.insert(format!("mode:{}", if b.mode == 0 { "byte" } else { "u16" }));
                }
                coverage.insert(format!("final-pad:{}", f.final_pad));
            }
            "pack" => {
                let f = nds_engine_codec::pack::PackFile::parse(bytes)
                    .map_err(|e| malformed("parse", e))?;
                coverage.insert(
                    match (f.more, f.part == f.total) {
                        (true, _) => "part:continued",
                        (false, true) => "part:whole",
                        (false, false) => "part:last",
                    }
                    .into(),
                );
            }
            _ => {}
        }
        coverage.insert(format!(
            "payload:{}",
            if inner_sig(&out) == "bin" {
                "bin"
            } else {
                "tagged"
            }
        ));
        with_file_hash(
            json!({
                "coverage": coverage,
                "decoded": hash_bytes(&out),
                "decoded_len": out.len(),
                "outcome": outcome,
                "variant": variant,
            }),
            bytes,
        )
    }
}

#[test]
fn engine_1ozl_reencode() {
    formatkit_corpus_test::run_dir("engine-1ozl-reencode", &Reencode("1ozl"));
}

#[test]
fn engine_asba_reencode() {
    formatkit_corpus_test::run_dir("engine-asba-reencode", &Reencode("asba"));
}

#[test]
fn engine_pack_reencode() {
    formatkit_corpus_test::run_dir("engine-pack-reencode", &Reencode("pack"));
}

#[test]
fn engine_rle_reencode() {
    formatkit_corpus_test::run_dir("engine-rle-reencode", &Reencode("rle!"));
}

#[test]
fn engine_lmpk_reencode() {
    formatkit_corpus_test::run_dir("engine-lmpk-reencode", &Reencode("lmpk"));
}

#[test]
fn engine_lmp2_reencode() {
    formatkit_corpus_test::run_dir("engine-lmp2-reencode", &Reencode("lmp2"));
}

#[test]
fn engine_asba() {
    formatkit_corpus_test::run_dir("engine-asba", &Asba);
}

#[test]
fn engine_pack() {
    formatkit_corpus_test::run_dir("engine-pack", &Pack);
}

#[test]
fn engine_rle() {
    formatkit_corpus_test::run_dir("engine-rle", &Rle);
}

#[test]
fn engine_lmpk() {
    formatkit_corpus_test::run_dir("engine-lmpk", &Lmp(nds_engine_codec::lmp::Kind::Zlib));
}

#[test]
fn engine_lmp2() {
    formatkit_corpus_test::run_dir("engine-lmp2", &Lmp(nds_engine_codec::lmp::Kind::Lzma));
}

#[test]
fn engine_1ozl() {
    formatkit_corpus_test::run_dir("engine-1ozl", &Lzo1);
}
