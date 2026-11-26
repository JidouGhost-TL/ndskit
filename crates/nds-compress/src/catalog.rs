//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{Capability, Category, FormatEntry};

/// Decode a tagged stream's declared size into decompressed bytes, and re-encode
/// arbitrary input back into a valid stream of the same method.
const TAGGED: &[Capability] = &[Capability::Parse, Capability::Decode, Capability::Author];

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "compression.lz10",
        category: Category::Compression,
        crate_name: "nds-compress",
        capabilities: TAGGED,
        tier: 2,
        signatures: &[],
        corpus_keys: &["tagged-lz10"],
        notes: "DS tagged LZ77 (method 0x10) stream: decoded to the declared size, and encoded from arbitrary input with explicit match-selection rules: greedy rule sets (minimum distance, nearest or farthest on ties) and a ring-buffer binary-tree match finder, each reproducing a family of shipped encoders.",
    },
    FormatEntry {
        id: "compression.lz11",
        category: Category::Compression,
        crate_name: "nds-compress",
        capabilities: TAGGED,
        tier: 2,
        signatures: &[],
        corpus_keys: &["tagged-lz11"],
        notes: "DS tagged extended LZ77 (method 0x11) stream with multi-byte match lengths, decoded and encoded from arbitrary input.",
    },
    FormatEntry {
        id: "compression.huffman",
        category: Category::Compression,
        crate_name: "nds-compress",
        capabilities: TAGGED,
        tier: 2,
        signatures: &[],
        corpus_keys: &["tagged-huff"],
        notes: "DS tagged Huffman stream (4- or 8-bit symbols), decoded and encoded from arbitrary input.",
    },
    FormatEntry {
        id: "compression.rle",
        category: Category::Compression,
        crate_name: "nds-compress",
        capabilities: TAGGED,
        tier: 2,
        signatures: &[],
        corpus_keys: &["tagged-rle"],
        notes: "DS tagged run-length stream, decoded and encoded from arbitrary input.",
    },
    FormatEntry {
        id: "compression.diff",
        category: Category::Compression,
        crate_name: "nds-compress",
        capabilities: TAGGED,
        tier: 2,
        signatures: &[],
        corpus_keys: &["tagged-diff"],
        notes: "DS tagged differential filter stream (8- or 16-bit width), decoded and encoded from arbitrary input.",
    },
    FormatEntry {
        id: "compression.backward",
        category: Category::Compression,
        crate_name: "nds-compress",
        capabilities: TAGGED,
        tier: 2,
        signatures: &[],
        corpus_keys: &["backward-overlay", "backward-arm9"],
        notes: "Backward-running LZ scheme used for compressed ARM9 overlays and the compressed ARM9 static module, decoded and encoded from arbitrary input with a packed-region footer.",
    },
    FormatEntry {
        id: "compression.lz77-wrapped",
        category: Category::Compression,
        crate_name: "nds-compress",
        capabilities: TAGGED,
        tier: 2,
        signatures: &["LZ77"],
        corpus_keys: &["wrapped-lz77"],
        notes: "`LZ77`-prefixed container around one or more tagged LZ77 (0x10) streams, in plain or chunked shape, decoded and encoded from arbitrary input.",
    },
];
