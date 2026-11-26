//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[FormatEntry {
    id: "font.nftr",
    category: Category::Font,
    crate_name: "nds-font",
    capabilities: caps::PDRE,
    tier: 2,
    signatures: &["NFTR"],
    corpus_keys: &["nitro-nftr"],
    notes: "NITRO-System NFTR font: glyph bitmaps (1 to 8 bpp), width and code-map blocks over resource versions 0.1 through 1.2, decoded to a PNG glyph sheet, BDF and JSON metrics, and edited by replacing glyph pixels.",
}];
