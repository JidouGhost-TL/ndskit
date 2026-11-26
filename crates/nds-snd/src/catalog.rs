//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "audio.sdat",
        category: Category::Audio,
        crate_name: "nds-snd",
        capabilities: caps::PDRE,
        tier: 2,
        signatures: &["SDAT"],
        corpus_keys: &["snd-sdat"],
        notes: "NITRO-Composer SDAT sound archive: SYMB/INFO/FAT/FILE sections decoded to JSON, members looked up by name, replaced and the archive repacked with aligned or explicit file layout.",
    },
    FormatEntry {
        id: "audio.sseq",
        category: Category::Audio,
        crate_name: "nds-snd",
        capabilities: caps::PDRE,
        tier: 2,
        signatures: &["SSEQ"],
        corpus_keys: &["snd-sseq"],
        notes: "NITRO-Composer SSEQ binary sequence: the command stream decoded and exported as a Standard MIDI File, items edited and relaid out.",
    },
    FormatEntry {
        id: "audio.ssar",
        category: Category::Audio,
        crate_name: "nds-snd",
        capabilities: caps::PDRE,
        tier: 2,
        signatures: &["SSAR"],
        corpus_keys: &["snd-ssar"],
        notes: "NITRO-Composer SSAR sequence archive: per-entry playback parameters over one shared command stream, each sequence decoded and exported as a Standard MIDI File, items edited and relaid out.",
    },
    FormatEntry {
        id: "audio.sbnk",
        category: Category::Audio,
        crate_name: "nds-snd",
        capabilities: caps::PDR,
        tier: 2,
        signatures: &["SBNK"],
        corpus_keys: &["snd-sbnk"],
        notes: "NITRO-Composer SBNK instrument bank: PCM, PSG, noise, drum-set and key-split instrument records decoded to JSON.",
    },
];
