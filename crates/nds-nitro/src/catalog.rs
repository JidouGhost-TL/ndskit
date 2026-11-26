//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[FormatEntry {
    id: "data.nitro-framing",
    category: Category::Data,
    crate_name: "nds-nitro",
    capabilities: caps::PRA,
    tier: 1,
    signatures: &[],
    corpus_keys: &[],
    notes: "Common NITRO-System binary file framing (16-byte file header and data blocks) shared by graphics, 3D, sound and archive formats, with opt-in block-offset-table and lenient-size variants, written back byte-identically or built fresh from blocks.",
}];
