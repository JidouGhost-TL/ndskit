//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "audio.swav",
        category: Category::Audio,
        crate_name: "nds-snd-wave",
        capabilities: caps::PDREA,
        tier: 2,
        signatures: &["SWAV"],
        corpus_keys: &["snd-swav"],
        notes: "NITRO-Composer SWAV single wave: PCM8, PCM16 and IMA-ADPCM sample data decoded to PCM and WAV, re-encoded from PCM and built fresh from parameters and samples.",
    },
    FormatEntry {
        id: "audio.swar",
        category: Category::Audio,
        crate_name: "nds-snd-wave",
        capabilities: caps::PDREA,
        tier: 2,
        signatures: &["SWAR"],
        corpus_keys: &["snd-swar"],
        notes: "NITRO-Composer SWAR wave archive: an offset table of embedded waves decoded to PCM and WAV, members replaced and the table rebuilt, and archives built fresh from a wave list.",
    },
    FormatEntry {
        id: "audio.strm",
        category: Category::Audio,
        crate_name: "nds-snd-wave",
        capabilities: caps::PDRE,
        tier: 2,
        signatures: &["STRM"],
        corpus_keys: &["snd-strm"],
        notes: "NITRO-Composer STRM stream: multi-channel PCM8, PCM16 and IMA-ADPCM blocks decoded to PCM and WAV, re-encoded from PCM into the same block layout.",
    },
    FormatEntry {
        id: "audio.voice-stream",
        category: Category::Audio,
        crate_name: "nds-snd-wave",
        capabilities: caps::PDR,
        tier: 2,
        signatures: &["STRM"],
        corpus_keys: &["snd-voice-stream"],
        notes: "Engine voice stream (STRM signature without a NITRO header; from our decompile of the game's own player): 60-byte frames of a 28-region transform speech codec decoded to 640 PCM16 samples each and WAV, sample-exact against the retail decoder; frames written back byte-identically.",
    },
];
