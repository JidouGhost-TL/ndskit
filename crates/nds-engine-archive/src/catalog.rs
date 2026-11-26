//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "archive.arch",
        category: Category::Archive,
        crate_name: "nds-engine-archive",
        capabilities: caps::PDREA,
        tier: 2,
        signatures: &["ARCH"],
        corpus_keys: &["engine-arch"],
        notes: "Engine ARCH archive in its two unrelated layouts sharing the magic (flat offset/size tables, and indexed name/entry/index sections with an optional byte-pair codec): members decoded, replaced and repacked, and archives built fresh from a member list.",
    },
    FormatEntry {
        id: "archive.kaph",
        category: Category::Archive,
        crate_name: "nds-engine-archive",
        capabilities: caps::PREA,
        tier: 2,
        signatures: &["KAPH"],
        corpus_keys: &["engine-kaph"],
        notes: "Engine KAPH pack of NITRO-System 3D files, in its sized and indexed slot layouts: members replaced and repacked, and packs built fresh from a slot/member list.",
    },
    FormatEntry {
        id: "archive.xapa",
        category: Category::Archive,
        crate_name: "nds-engine-archive",
        capabilities: caps::PDREA,
        tier: 2,
        signatures: &["XapA"],
        corpus_keys: &["engine-xapa"],
        notes: "Engine XapA archive: tagged, optionally named members stored or LZSS-coded, decoded, replaced and repacked, and archives built fresh from a member list.",
    },
];
