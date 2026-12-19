//! Golden-corpus tests over real compressed data (see `CONVENTIONS.md`, "Corpus tests").
//!
//! - `tagged-lz10`, `tagged-lz11`, `tagged-huff`, `tagged-rle`, `tagged-diff`: one
//!   tag-headed stream per sample. The digest records the header, consumed length and
//!   tail, a hash of the decoded bytes, and whether re-encoding with the matching
//!   encoder decodes back to the same bytes (and whether it is byte-identical).
//! - `wrapped-lz77`: one `LZ77`-prefixed stream (either `wrapped` shape) per sample. The
//!   digest records the shape, a hash of the decoded bytes, and whether re-encoding gives
//!   the stored bytes back.
//! - `backward-overlay`: a stored overlay file; `args` carry the overlay-table
//!   `compressed_size` and `ram_size`, and optionally `capture`, a sidecar holding the
//!   loader's decoded output to compare against.
//! - `backward-arm9`: an ARM9 static module as stored; `args` carry its `ram_address`,
//!   the `trailer` bytes that follow it in the image (hex) and optionally `capture`.
//!
//! - `tagged-lz-reproduce`: one tagged `0x10` or `0x11` stream per sample, as a rebuild
//!   re-encodes it: a hash of the decoded bytes and the encoder policy
//!   (`lz::reproduce`: greedy rule sets, the stream's own minimum distance, the literal
//!   tail, the tree
//!   match finder) that gives the stored bytes back, or `no-policy-match`.
//!
//! Tagged LZ and Huffman digests also record which shipped-rule encoder (if any)
//! reproduces the stream byte for byte (`shipped`), and overlay digests whether
//! [`backward::EncodeRules::SHIPPED`] does.
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_codec::{
    encode_tagged_delta, encode_tagged_huffman, encode_tagged_lz77, encode_tagged_lz77_extended,
    encode_tagged_rle, TaggedDeltaWidth, TaggedHuffmanWidth,
};
use formatkit_corpus_test::{corpus_root, hash_bytes, with_file_hash, Args, Digest};
use nds_compress::{backward, huffman, lz, wrapped, DEFAULT_MAX_OUTPUT};
use serde_json::json;

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

/// A companion file named by `args[role]`, read from `<corpus>/<key>/`.
fn sidecar(key: &str, args: &Args, role: &str) -> formatkit_core::Result<Option<Vec<u8>>> {
    let Some(name) = args.str(role) else {
        return Ok(None);
    };
    let root = corpus_root(&format!("{key} {role} sidecar"))
        .ok_or_else(|| malformed(role, "no corpus configured"))?;
    std::fs::read(root.join(key).join(name))
        .map(Some)
        .map_err(|e| malformed(role, e))
}

fn hex_bytes(s: &str) -> formatkit_core::Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return Err(malformed("hex", "odd length"));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|e| malformed("hex", e)))
        .collect()
}

/// Compare decoded output against a capture of the loader's result: the decoded bytes
/// must be a prefix of the capture.
fn capture_matches(decoded: &[u8], capture: &[u8]) -> bool {
    capture.get(..decoded.len()) == Some(decoded)
}

struct Tagged {
    tags: &'static [u8],
}

impl Tagged {
    fn variant(tag: u8) -> &'static str {
        match tag {
            0x10 => "lz10",
            0x11 => "lz11",
            0x24 => "huff4",
            0x28 => "huff8",
            0x30 => "rle",
            0x81 => "diff8",
            0x82 => "diff16",
            _ => "other",
        }
    }

    fn reencode(tag: u8, data: &[u8]) -> formatkit_core::Result<Vec<u8>> {
        match tag {
            0x10 => encode_tagged_lz77(data),
            0x11 => encode_tagged_lz77_extended(data),
            0x24 => encode_tagged_huffman(data, TaggedHuffmanWidth::Bits4),
            0x28 => encode_tagged_huffman(data, TaggedHuffmanWidth::Bits8),
            0x30 => encode_tagged_rle(data),
            0x81 => encode_tagged_delta(data, TaggedDeltaWidth::Bits8),
            0x82 => encode_tagged_delta(data, TaggedDeltaWidth::Bits16),
            t => Err(malformed("tag", format!("{t:#04x}"))),
        }
    }
}

/// The shipped-rule encoder that reproduces `stored` (its consumed extent) from
/// `decoded`, as a coverage-friendly name, plus the probed minimum distance.
fn shipped_rule(tag: u8, decoded: &[u8], stored: &[u8]) -> (Option<String>, Option<usize>) {
    let lz_enc = |r: lz::Rules| match tag {
        0x10 => lz::encode(decoded, r).ok(),
        _ => lz::encode_extended(decoded, r).ok(),
    };
    match tag {
        0x10 | 0x11 => {
            for r in lz::Rules::ALL {
                if lz_enc(r).as_deref() == Some(stored) {
                    return (Some(r.name()), None);
                }
            }
            let m = lz::min_distance_used(stored).unwrap_or(4096);
            if m > 2 {
                for tie in [lz::Tie::Nearest, lz::Tie::Farthest] {
                    let r = lz::Rules {
                        min_distance: m,
                        tie,
                    };
                    if lz_enc(r).as_deref() == Some(stored) {
                        let t = if tie == lz::Tie::Nearest {
                            "near"
                        } else {
                            "far"
                        };
                        return (Some(format!("far-minimum-{t}")), Some(m));
                    }
                }
            }
            (None, None)
        }
        0x24 | 0x28 => {
            let w = if tag == 0x24 {
                huffman::Width::Bits4
            } else {
                huffman::Width::Bits8
            };
            let hit = huffman::encode(decoded, w).as_deref() == Some(stored);
            (hit.then(|| "huffman-layout".to_owned()), None)
        }
        _ => (None, None),
    }
}

impl Digest for Tagged {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let tag = *bytes.first().ok_or_else(|| malformed("stream", "empty"))?;
        if !self.tags.contains(&tag) {
            return Err(malformed("tag", format!("{tag:#04x} is outside this key")));
        }
        let out =
            nds_compress::decode(bytes, DEFAULT_MAX_OUTPUT).map_err(|e| malformed("decode", e))?;
        let tail = &bytes[out.consumed.min(bytes.len())..];
        let header_size = bytes
            .get(1..4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0]))
            .unwrap_or(0);
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("variant:{}", Self::variant(tag)));
        coverage.insert(
            if header_size == 0 {
                "header:extended-size"
            } else {
                "header:24-bit-size"
            }
            .to_owned(),
        );
        coverage.insert(
            match tail.len() {
                0 => "tail:none",
                _ if tail.iter().all(|&b| b == 0) => "tail:zero-padding",
                _ => "tail:data",
            }
            .to_owned(),
        );
        let again = Self::reencode(tag, &out.bytes).map_err(|e| malformed("encode", e))?;
        let redecoded = nds_compress::decode(&again, DEFAULT_MAX_OUTPUT)
            .map_err(|e| malformed("re-decode", e))?;
        let reencode_ok = redecoded.bytes == out.bytes;
        let reencode_identical = again == bytes[..out.consumed.min(bytes.len())];
        if !reencode_ok {
            coverage.insert("reencode:differs".into());
        } else if reencode_identical {
            coverage.insert("reencode:identical".into());
        } else {
            coverage.insert("reencode:equivalent".into());
        }
        let (shipped, shipped_min_distance) =
            shipped_rule(tag, &out.bytes, &bytes[..out.consumed.min(bytes.len())]);
        if matches!(tag, 0x10 | 0x11 | 0x24 | 0x28) {
            coverage.insert(format!("shipped:{}", shipped.as_deref().unwrap_or("none")));
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "shipped": shipped,
                "shipped_min_distance": shipped_min_distance,
                "tag": tag,
                "header_size": header_size,
                "consumed": out.consumed,
                "tail_len": tail.len(),
                "decoded_len": out.bytes.len(),
                "decoded_hash": hash_bytes(&out.bytes),
                "reencode_ok": reencode_ok,
                "reencode_identical": reencode_identical,
            }),
            bytes,
        )
    }
}

/// A tagged LZ stream as a rebuild layer (see the module notes).
struct LzReproduce;

impl Digest for LzReproduce {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        use nds_compress::reproduce::Outcome;
        let tag = *bytes.first().ok_or_else(|| malformed("stream", "empty"))?;
        if tag != 0x10 && tag != 0x11 {
            return Err(malformed("tag", format!("{tag:#04x} is outside this key")));
        }
        let out =
            nds_compress::decode(bytes, DEFAULT_MAX_OUTPUT).map_err(|e| malformed("decode", e))?;
        let tail = &bytes[out.consumed.min(bytes.len())..];
        // Zero padding to a multiple of 4 is the only tail a rebuild re-creates.
        let pad4 = !tail.is_empty();
        if pad4
            && (tail.len() > 3 || tail.iter().any(|&b| b != 0) || !bytes.len().is_multiple_of(4))
        {
            return Err(malformed("tail", "not zero padding to 4 bytes"));
        }
        let framing = lz::Framing {
            extended: tag == 0x11,
            prefix: b"",
            pad4,
        };
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("variant:{}", Tagged::variant(tag)));
        coverage.insert(if pad4 { "tail:align-4" } else { "tail:none" }.to_owned());
        let policy = match lz::reproduce(bytes, &out.bytes, framing) {
            Outcome::Exact { bytes: b, variant } => {
                if b != bytes {
                    return Err(malformed(
                        "reproduce",
                        "exact outcome differs from the input",
                    ));
                }
                // The family, not the measured distance (`min4-near`, `tree-fill00`).
                let family = if variant.starts_with("tree") {
                    variant.clone()
                } else if lz::Rules::ALL.iter().any(|r| r.name() == variant)
                    || variant.ends_with("-tail3")
                {
                    format!("greedy-{variant}")
                } else {
                    "greedy-own-minimum".to_owned()
                };
                coverage.insert(format!("policy:{family}"));
                Some(variant)
            }
            Outcome::PassThrough(p) => {
                coverage.insert(format!("outcome:{}", p.reason));
                None
            }
        };
        with_file_hash(
            json!({
                "coverage": coverage,
                "policy": policy,
                "tag": tag,
                "consumed": out.consumed,
                "decoded_len": out.bytes.len(),
                "decoded_hash": hash_bytes(&out.bytes),
            }),
            bytes,
        )
    }
}

struct Wrapped;

impl Digest for Wrapped {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let (shape, out) =
            wrapped::decode(bytes, DEFAULT_MAX_OUTPUT).map_err(|e| malformed("decode", e))?;
        let again = wrapped::encode(shape, &out).map_err(|e| malformed("encode", e))?;
        let reencode_identical = again == bytes;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("shape:{}", shape.name()));
        if shape == wrapped::Wrapper::Chunked {
            coverage.insert(
                if out.len() > wrapped::CHUNK {
                    "chunks:several"
                } else {
                    "chunks:one"
                }
                .to_owned(),
            );
        }
        coverage.insert(
            if reencode_identical {
                "reencode:identical"
            } else {
                "reencode:differs"
            }
            .to_owned(),
        );
        with_file_hash(
            json!({
                "coverage": coverage,
                "shape": shape.name(),
                "decoded_len": out.len(),
                "decoded_hash": hash_bytes(&out),
                "reencode_identical": reencode_identical,
            }),
            bytes,
        )
    }
}

fn backward_reencode(decoded: &[u8], coverage: &mut BTreeSet<String>) -> serde_json::Value {
    match backward::encode(decoded) {
        Some(enc) => {
            let ok = backward::decode(&enc, DEFAULT_MAX_OUTPUT).ok().as_deref() == Some(decoded);
            coverage.insert(
                if ok {
                    "reencode:ok"
                } else {
                    "reencode:differs"
                }
                .into(),
            );
            json!(ok)
        }
        None => {
            coverage.insert("reencode:no-gain".into());
            serde_json::Value::Null
        }
    }
}

struct BackwardOverlay;

impl Digest for BackwardOverlay {
    fn digest(&self, bytes: &[u8], args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let compressed_size = args
            .u32("compressed_size")
            .ok_or_else(|| malformed("args", "compressed_size is required"))?;
        let ram_size = args
            .u32("ram_size")
            .ok_or_else(|| malformed("args", "ram_size is required"))?;
        let decoded =
            backward::decode_overlay(compressed_size, ram_size, bytes, DEFAULT_MAX_OUTPUT)
                .map_err(|e| malformed("decode", e))?;
        let packed = &bytes[..compressed_size as usize];
        let footer = backward::Footer::parse(packed).map_err(|e| malformed("footer", e))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(
            if (compressed_size as usize) < bytes.len() {
                "stored:slack"
            } else {
                "stored:exact"
            }
            .to_owned(),
        );
        coverage.insert(
            if footer.packed_len as usize == packed.len() {
                "packed:whole"
            } else {
                "packed:suffix"
            }
            .to_owned(),
        );
        let reencode_ok = backward_reencode(&decoded, &mut coverage);
        let shipped = |rules| {
            backward::encode_with(&decoded, rules).map(|mut e| {
                e.extend_from_slice(&bytes[packed.len()..]);
                e == bytes
            })
        };
        let shipped_identical = shipped(backward::EncodeRules::SHIPPED);
        match shipped_identical {
            Some(true) => {
                coverage.insert("shipped:identical".into());
                if shipped(backward::EncodeRules::SHIPPED_MOST_SAVING) != Some(true) {
                    coverage.insert("cut:short-of-most-saving".into());
                }
            }
            Some(false) => {
                coverage.insert("shipped:differs".into());
            }
            None => {
                coverage.insert("shipped:no-gain".into());
            }
        }
        let capture = sidecar("backward-overlay", args, "capture")?;
        let matches_capture = capture.map(|c| capture_matches(&decoded, &c));
        if let Some(m) = matches_capture {
            coverage.insert(format!("capture:{}", if m { "matches" } else { "differs" }));
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "footer_len": footer.footer_len,
                "packed_len": footer.packed_len,
                "extra_len": footer.extra_len,
                "decoded_len": decoded.len(),
                "decoded_hash": hash_bytes(&decoded),
                "reencode_ok": reencode_ok,
                "shipped_identical": shipped_identical,
                "matches_capture": matches_capture,
            }),
            bytes,
        )
    }
}

struct BackwardArm9;

impl Digest for BackwardArm9 {
    fn digest(&self, bytes: &[u8], args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let ram_address = args
            .u32("ram_address")
            .ok_or_else(|| malformed("args", "ram_address is required"))?;
        let trailer = hex_bytes(args.str("trailer").unwrap_or(""))?;
        let params = backward::find_module_params(bytes, &trailer, ram_address)
            .ok_or_else(|| malformed("module params", "not found"))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(
            if trailer.get(..4) == Some(&backward::MODULE_PARAMS_MAGIC[1].to_le_bytes()) {
                "params:via-trailer"
            } else {
                "params:via-scan"
            }
            .to_owned(),
        );
        let decoded = backward::decode_arm9(bytes, ram_address, &params, DEFAULT_MAX_OUTPUT)
            .map_err(|e| malformed("decode", e))?;
        let (decoded_len, decoded_hash, reencode_ok, matches_capture) = match &decoded {
            None => {
                coverage.insert("module:raw".into());
                (None, None, serde_json::Value::Null, None)
            }
            Some(d) => {
                coverage.insert("module:compressed".into());
                let r = backward_reencode(d, &mut coverage);
                let capture = sidecar("backward-arm9", args, "capture")?;
                let m = capture.map(|c| capture_matches(d, &c));
                if let Some(m) = m {
                    coverage.insert(format!("capture:{}", if m { "matches" } else { "differs" }));
                }
                (Some(d.len()), Some(hash_bytes(d)), r, m)
            }
        };
        with_file_hash(
            json!({
                "coverage": coverage,
                "params_offset": params.offset,
                "static_end": params.static_end,
                "compressed_end": params.compressed_end,
                "decoded_len": decoded_len,
                "decoded_hash": decoded_hash,
                "reencode_ok": reencode_ok,
                "matches_capture": matches_capture,
            }),
            bytes,
        )
    }
}

#[test]
fn tagged_lz10_matches_spec() {
    formatkit_corpus_test::run_dir("tagged-lz10", &Tagged { tags: &[0x10] });
}

#[test]
fn tagged_lz_reproduce_matches_spec() {
    formatkit_corpus_test::run_dir("tagged-lz-reproduce", &LzReproduce);
}

#[test]
fn tagged_lz11_matches_spec() {
    formatkit_corpus_test::run_dir("tagged-lz11", &Tagged { tags: &[0x11] });
}

#[test]
fn tagged_huff_matches_spec() {
    formatkit_corpus_test::run_dir(
        "tagged-huff",
        &Tagged {
            tags: &[0x24, 0x28],
        },
    );
}

#[test]
fn tagged_rle_matches_spec() {
    formatkit_corpus_test::run_dir("tagged-rle", &Tagged { tags: &[0x30] });
}

#[test]
fn tagged_diff_matches_spec() {
    formatkit_corpus_test::run_dir(
        "tagged-diff",
        &Tagged {
            tags: &[0x81, 0x82],
        },
    );
}

#[test]
fn backward_overlay_matches_spec() {
    formatkit_corpus_test::run_dir("backward-overlay", &BackwardOverlay);
}

#[test]
fn backward_arm9_matches_spec() {
    formatkit_corpus_test::run_dir("backward-arm9", &BackwardArm9);
}

#[test]
fn wrapped_lz77_matches_spec() {
    formatkit_corpus_test::run_dir("wrapped-lz77", &Wrapped);
}
