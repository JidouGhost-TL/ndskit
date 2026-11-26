//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[FormatEntry {
    id: "audio.sad",
    category: Category::Audio,
    crate_name: "nds-sad",
    capabilities: caps::PDR,
    tier: 2,
    signatures: &["sadl"],
    corpus_keys: &["sad-stream"],
    notes: "Engine sadl-signature stream audio (.sad, unrelated to the NITRO-Composer .sadl label files): header fields decoded to JSON, the IMA-ADPCM and half-rate IMA-ADPCM codecs decoded to PCM and WAV, kept byte-identical.",
}];
