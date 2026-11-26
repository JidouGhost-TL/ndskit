//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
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
    FormatEntry {
        id: "archive.rev",
        category: Category::Archive,
        crate_name: "nds-engine-archive",
        capabilities: caps::PRA,
        tier: 2,
        signatures: &[".REV"],
        corpus_keys: &["engine-rev"],
        notes: "Engine .REV chunk file (layout from the engine's chunk reader): .REV header (kind, family, name) and 4-byte-aligned tagged chunks with zero padding and the unread tail kept byte-identical and buildable from a chunk list; chunk payloads stay opaque.",
    },
    FormatEntry {
        id: "data.sound-bind-list",
        category: Category::Data,
        crate_name: "nds-engine-archive",
        capabilities: caps::PRA,
        tier: 2,
        signatures: &["WAVE"],
        corpus_keys: &["engine-soundlist"],
        notes: "Engine sound bind list (WAVE / BANK / SEQ chunks of u32 resource ids, layout from the engine's three bind passes): id tables kept byte-identical and buildable from id lists.",
    },
    FormatEntry {
        id: "data.sdat-record-pack",
        category: Category::Data,
        crate_name: "nds-engine-archive",
        capabilities: caps::PRA,
        tier: 2,
        signatures: &["SDAT"],
        corpus_keys: &["engine-sdat-record-pack"],
        notes: "Engine record pack signed SDAT without a NITRO-System header (corpus-derived): id/kind/offset index, zero padding and self-sized records kept byte-identical and buildable from a record list; payloads stay opaque.",
    },
];
