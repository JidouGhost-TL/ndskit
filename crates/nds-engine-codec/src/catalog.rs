//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Capability, Category, FormatEntry};

/// Decode a headerless stream to its declared size, and encode arbitrary input back
/// into a valid stream (not necessarily the shipped encoder's exact bytes).
const DA: &[Capability] = &[Capability::Decode, Capability::Author];

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "compression.1ozl",
        category: Category::Compression,
        crate_name: "nds-engine-codec",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["1OZL"],
        corpus_keys: &["engine-1ozl"],
        notes: "Engine 1OZL header in front of one LZO1X-grammar stream: decoded to the declared size and re-encoded from arbitrary input. The encoder (nds_compress::lzo1x) reproduces the shipped lazy-matching parse, so a rebuild re-encodes the shipped streams byte for byte; an LZO1X-1 encoder and a registered engine (layer::set_lzo1x_engine) are tried after it.",
    },
    FormatEntry {
        id: "compression.pack",
        category: Category::Compression,
        crate_name: "nds-engine-codec",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["PACK"],
        corpus_keys: &["engine-pack"],
        notes: "Engine PACK header in front of one tagged (0x10) LZ stream, possibly one part of a decoded object split across several files: decoded, joined across parts and re-encoded from arbitrary input, kept byte-identical; every part's stream re-encodes byte-identically with the shipped greedy rules.",
    },
    FormatEntry {
        id: "compression.rle-block",
        category: Category::Compression,
        crate_name: "nds-engine-codec",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["RLE!"],
        corpus_keys: &["engine-rle"],
        notes: "Engine RLE! run-length blocks (byte or 16-bit units): decoded and re-encoded from arbitrary input, kept byte-identical; every block re-encodes byte-identically with the shipped encoder.",
    },
    FormatEntry {
        id: "compression.lmpk",
        category: Category::Compression,
        crate_name: "nds-engine-codec",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["LMPK"],
        corpus_keys: &["engine-lmpk"],
        notes: "Engine LMPK header in front of one complete zlib stream: decoded and re-encoded with formatkit's zlib encoder (not the shipped encoder's exact bytes), kept byte-identical. A rebuild reproduces the shipped stream with zlib-historic (identify, then deflate at the identified release class and parameters) and carries it as stored when no covered class reproduces it.",
    },
    FormatEntry {
        id: "compression.lmp2",
        category: Category::Compression,
        crate_name: "nds-engine-codec",
        capabilities: caps::PDR,
        tier: 2,
        signatures: &["LMP2"],
        corpus_keys: &["engine-lmp2"],
        notes: "Engine LMP2 header in front of one LZMA-alone stream: decoded and kept byte-identical; re-encoded byte for byte by the LZMA SDK reference encoder at its tools' defaults (nds-lzma: 128 fast bytes, bt4 match finder, the header's properties and dictionary).",
    },
    FormatEntry {
        id: "compression.asba",
        category: Category::Compression,
        crate_name: "nds-engine-codec",
        capabilities: &[Capability::Decode, Capability::Reproduce, Capability::Author],
        tier: 2,
        signatures: &[],
        corpus_keys: &["engine-asba"],
        notes: "Engine ASBASEFILE00 header in front of one SDK tagged LZ stream: decoded to the declared size and re-encoded from arbitrary input with the shipped greedy match rules, which reproduce the shipped file byte-identically.",
    },
    FormatEntry {
        id: "compression.bpe",
        category: Category::Compression,
        crate_name: "nds-engine-codec",
        capabilities: DA,
        tier: 1,
        signatures: &[],
        corpus_keys: &[],
        notes: "Block byte-pair encoding used by indexed ARCH and KAPH archive members: decoded by table expansion, and a stored-block encoder that always decodes back to its input (not the shipped encoder's pairing).",
    },
    FormatEntry {
        id: "compression.xap-lz",
        category: Category::Compression,
        crate_name: "nds-engine-codec",
        capabilities: DA,
        tier: 1,
        signatures: &[],
        corpus_keys: &[],
        notes: "LZSS codec of XapA archive members tagged `2`: decoded by the shipped grammar and re-encoded from arbitrary input with a binary-tree LZSS matcher.",
    },
];
