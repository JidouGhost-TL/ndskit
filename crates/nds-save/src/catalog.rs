//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "save.definition",
        category: Category::Save,
        crate_name: "nds-save",
        capabilities: caps::PDE,
        tier: 2,
        signatures: &[],
        corpus_keys: &["save-def-checksums"],
        notes: "Declarative save definition (ndskit.save-def/1): the cross-kit save-constraint document (media and wrong-size guards, slots, checksums by algorithm and covered range, typed fields with value rules) plus exact checksum parameters and an optional container map, checked, read, edited, fixed and synthesized by one engine. Kit checksum kinds beyond the schema (bit-serial CRC registers, weighted sums, Jenkins lookup2, SHA-1 / HMAC-SHA1, stride-0 sums) and rules (conditions, any-of copies with a newest counter, requirements, soft checks, length fields, pointers, repeats) are checked on real game saves in the corpus. Per-title definitions are data supplied by the user.",
    },
    FormatEntry {
        id: "save.block-journal",
        category: Category::Save,
        crate_name: "nds-save",
        capabilities: caps::PDRE,
        tier: 2,
        signatures: &[],
        corpus_keys: &["save-block-journal"],
        notes: "Block-journal save container: fixed-size blocks carrying numbered file chunks, guarded by a sum8 pair, magic, version and generation toggle, with the newest write counter selected, fields decoded, repaired and written back unchanged.",
    },
    FormatEntry {
        id: "save.slot-records",
        category: Category::Save,
        crate_name: "nds-save",
        capabilities: caps::PDRE,
        tier: 2,
        signatures: &[],
        corpus_keys: &["save-slot-records"],
        notes: "Fixed-stride slot-record save container: one checksum and magic per slot, a bad slot reading as empty, with fields decoded, repaired and written back unchanged.",
    },
    FormatEntry {
        id: "save.copy-pair-records",
        category: Category::Save,
        crate_name: "nds-save",
        capabilities: caps::PDRE,
        tier: 2,
        signatures: &[],
        corpus_keys: &["save-copy-pair-records"],
        notes: "Copy-pair save container: named records kept in two or more full copies with a payload checksum and used flag, the first valid copy selected, with fields decoded, repaired and written back unchanged.",
    },
    FormatEntry {
        id: "save.crc-chained-blocks",
        category: Category::Save,
        crate_name: "nds-save",
        capabilities: caps::PDRE,
        tier: 2,
        signatures: &[],
        corpus_keys: &["save-crc-chained-blocks"],
        notes: "CRC-chained-block save container: head and tail signatures around a chain of CRC-16/CCITT-guarded blocks, with fields decoded, repaired and written back unchanged.",
    },
    FormatEntry {
        id: "save.flash-directory",
        category: Category::Save,
        crate_name: "nds-save",
        capabilities: caps::PDRE,
        tier: 2,
        signatures: &[],
        corpus_keys: &["save-flash-directory"],
        notes: "FLASH directory save container: superblocks holding a directory of named files with CRC-32-guarded, copy-on-write allocations, with fields decoded, repaired and written back unchanged.",
    },
];
