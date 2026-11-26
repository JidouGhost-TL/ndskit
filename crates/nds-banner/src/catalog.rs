//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[FormatEntry {
    id: "rom.banner",
    category: Category::Rom,
    crate_name: "nds-banner",
    capabilities: caps::PDREA,
    tier: 2,
    signatures: &[],
    corpus_keys: &["rom-banner", "rom-banner-embedded"],
    notes: "Cartridge banner versions 1 through 3 and the TWL animated banner: localized titles, 32x32 icon and animation frames, decoded to PNG and JSON, edited by title or checksum update, and built fresh from an icon and titles.",
}];
