//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[FormatEntry {
    id: "model.bdl0",
    category: Category::Model,
    crate_name: "nds-nspace",
    capabilities: caps::PDR,
    tier: 2,
    signatures: &["BDL0"],
    corpus_keys: &["nspace-bdl0"],
    notes: "nSpace engine model files (.nsbmd, BDL0): a model set with texture and palette bindings and an embedded NITRO-System TEX0 texture block, decoded to RGBA for every bound or guessed texture/palette pair.",
}];
