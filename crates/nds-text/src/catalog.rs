//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "text.bmg",
        category: Category::Text,
        crate_name: "nds-text",
        capabilities: caps::PDREA,
        tier: 2,
        signatures: &["MESG"],
        corpus_keys: &["text-mesgbmg1"],
        notes: "MessageEditor MESGbmg1 message resource: INF1/DAT1/STR1/MID1/FLW1/FLI1 blocks, messages decoded to escaped text and exported to JSON and PO, edited and relaid out, and built fresh from parts.",
    },
    FormatEntry {
        id: "text.mesg-table",
        category: Category::Text,
        crate_name: "nds-text",
        capabilities: caps::PDR,
        tier: 2,
        signatures: &["MESG"],
        corpus_keys: &["text-mesg-table"],
        notes: "Engine MESG message table (a file-size word where MESGbmg1 has its type; corpus-derived): ID/flag/offset entries over NUL-terminated UTF-16LE messages with 0xFFFF control codes of corpus-derived arity, decoded to escaped text and JSON and written back byte-identically.",
    },
    FormatEntry {
        id: "text.fixed-records",
        category: Category::Text,
        crate_name: "nds-text",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &[],
        corpus_keys: &["text-fixed-records"],
        notes: "Detected fixed-width string records (printable ASCII, zero-padded to one record width; corpus-derived): strings decoded to JSON and written back byte-identically.",
    },
    FormatEntry {
        id: "text.strl",
        category: Category::Text,
        crate_name: "nds-text",
        capabilities: caps::PDREA,
        tier: 2,
        signatures: &[],
        corpus_keys: &["text-strl"],
        notes: "Engine .STRL string table: fixed 16-byte records with a hashed id over a UTF-16LE string pool, decoded to escaped text, edited and built fresh from records.",
    },
    FormatEntry {
        id: "text.gnal",
        category: Category::Text,
        crate_name: "nds-text",
        capabilities: caps::PDREA,
        tier: 2,
        signatures: &["GNAL"],
        corpus_keys: &["text-gnal"],
        notes: "Engine GNAL localisation file: wide or compact entry headers over UTF-16LE or CP1252 lines, decoded to escaped text, edited and built fresh from entries.",
    },
    FormatEntry {
        id: "text.offset-table",
        category: Category::Text,
        crate_name: "nds-text",
        capabilities: caps::PDRE,
        tier: 2,
        signatures: &[],
        corpus_keys: &["text-offset-table"],
        notes: "Detected offset-table string container (header, offset table and string pool over several addressing and header-field conventions), decoded to escaped text, relaid out after edits and written back byte-identically.",
    },
];
