//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "rom.filesystem",
        category: Category::Rom,
        crate_name: "nds-fs",
        capabilities: caps::PRE,
        tier: 2,
        signatures: &[],
        corpus_keys: &["rom-filesystem"],
        notes: "Cartridge file allocation table and name tree joined into one file walk, extracted to a host tree, and repacked byte-identically or with replacement files under the documented layout policy.",
    },
    FormatEntry {
        id: "rom.overlay-table",
        category: Category::Rom,
        crate_name: "nds-fs",
        capabilities: caps::PRE,
        tier: 2,
        signatures: &[],
        corpus_keys: &["rom-filesystem"],
        notes: "ARM9 and ARM7 overlay header tables referencing cartridge FAT file ids, with editable records re-serialized losslessly.",
    },
];
