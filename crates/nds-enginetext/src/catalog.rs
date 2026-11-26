//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "text.taginfo",
        category: Category::Text,
        crate_name: "nds-enginetext",
        capabilities: caps::PDR,
        tier: 2,
        signatures: &[],
        corpus_keys: &["enginetext-taginfo"],
        notes: "Engine `<INFO>` tag-record file (.bxi): tagged records, some carrying embedded binary payloads, decoded to escaped text and JSON, kept byte-identical.",
    },
    FormatEntry {
        id: "text.labeldefs",
        category: Category::Text,
        crate_name: "nds-enginetext",
        capabilities: caps::PDR,
        tier: 2,
        signatures: &[],
        corpus_keys: &["enginetext-labeldefs"],
        notes: "NITRO-SDK 2D converter label-definition header (*_LBLDEFS.h): numbered animation labels and the converter banner decoded to JSON, kept byte-identical.",
    },
    FormatEntry {
        id: "text.comment-text",
        category: Category::Text,
        crate_name: "nds-enginetext",
        capabilities: caps::PDR,
        tier: 2,
        signatures: &[],
        corpus_keys: &["enginetext-comment-text"],
        notes: "Comment-led engine script/table text: lines and `Name(...)` calls decoded to escaped text and JSON, kept byte-identical including line endings.",
    },
    FormatEntry {
        id: "text.manifest",
        category: Category::Text,
        crate_name: "nds-enginetext",
        capabilities: caps::PDR,
        tier: 2,
        signatures: &[],
        corpus_keys: &["enginetext-manifest"],
        notes: "Engine keyword-statement manifest text (`Texture \"...\"`, `Model \"...\"`, ...): lexed statements decoded to JSON, kept byte-identical.",
    },
    FormatEntry {
        id: "text.loch",
        category: Category::Text,
        crate_name: "nds-enginetext",
        capabilities: caps::PDR,
        tier: 2,
        signatures: &["LOCH"],
        corpus_keys: &["enginetext-loch"],
        notes: "Engine LOCH localized string table (layout from the engine's string lookup): flags, selected LOCL section, counted string offsets from the section start, UTF-16LE strings decoded to JSON, kept byte-identical.",
    },
    FormatEntry {
        id: "text.rtx",
        category: Category::Text,
        crate_name: "nds-enginetext",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["TXET"],
        corpus_keys: &["enginetext-rtx"],
        notes: "Engine .rtx string table (a TXET magic that is not the Onyx texture object): flagged entries with UTF-16 lengths and starts over NUL-terminated UTF-16LE strings, layout from the corpus; decoded to escaped text, kept byte-identical and built fresh from strings.",
    },
];
