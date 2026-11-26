//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "gfx.ncer",
        category: Category::Gfx,
        crate_name: "nds-g2d-cell",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["NCER"],
        corpus_keys: &["nitro-ncer", "nitro-cell-render"],
        notes: "NITRO-System NCER cell banks: OAM lists per cell with bounding rectangles, flip and VRAM-transfer attributes, decoded to RGBA composites with character and palette data and built from an authored cell list.",
    },
    FormatEntry {
        id: "gfx.nmcr",
        category: Category::Gfx,
        crate_name: "nds-g2d-cell",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["NMCR"],
        corpus_keys: &["nitro-nmcr"],
        notes: "NITRO-System NMCR multi-cell banks: node trees combining cell-animation sequences with position and play-mode attributes, exported to JSON and built from an authored node list.",
    },
    FormatEntry {
        id: "animation.nanr",
        category: Category::Animation,
        crate_name: "nds-g2d-cell",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["NANR"],
        corpus_keys: &["nitro-nanr"],
        notes: "NITRO-System NANR cell-animation banks: per-sequence frame lists with index, SRT and translation content, exported to JSON and built from an authored sequence list.",
    },
    FormatEntry {
        id: "animation.nmar",
        category: Category::Animation,
        crate_name: "nds-g2d-cell",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["NMAR"],
        corpus_keys: &["nitro-nmar"],
        notes: "NANR-compatible animation banks whose sequences address multi-cells instead of single cells.",
    },
    FormatEntry {
        id: "animation.nenr",
        category: Category::Animation,
        crate_name: "nds-g2d-cell",
        capabilities: caps::PDRA,
        tier: 1,
        signatures: &["NENR"],
        corpus_keys: &[],
        notes: "NITRO-System NENR entity banks associating cell or multi-cell animation sequence indices with entities; exercised only by a synthetic, hand-built fixture.",
    },
];
