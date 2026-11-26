//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "gfx.nclr",
        category: Category::Gfx,
        crate_name: "nds-g2d",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["NCLR"],
        corpus_keys: &["nitro-nclr"],
        notes: "NITRO-System NCLR palettes: plain and extended color tables, optional PCMP-compressed indices, decoded to RGBA swatches and built from a color list.",
    },
    FormatEntry {
        id: "gfx.ncpr",
        category: Category::Gfx,
        crate_name: "nds-g2d",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["NCPR"],
        corpus_keys: &["nitro-ncpr"],
        notes: "NCLR-compatible palettes stored under the older NCPR signature.",
    },
    FormatEntry {
        id: "gfx.ncgr",
        category: Category::Gfx,
        crate_name: "nds-g2d",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["NCGR"],
        corpus_keys: &["nitro-ncgr"],
        notes: "NITRO-System NCGR character data in 2D character-pixel layout, 4bpp and 8bpp, decoded to an RGBA character sheet and built from raw character data.",
    },
    FormatEntry {
        id: "gfx.ncbr",
        category: Category::Gfx,
        crate_name: "nds-g2d",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["NCBR"],
        corpus_keys: &["nitro-ncbr"],
        notes: "NCGR-compatible character data stored in bitmap pixel layout.",
    },
    FormatEntry {
        id: "gfx.nscr",
        category: Category::Gfx,
        crate_name: "nds-g2d",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["NSCR"],
        corpus_keys: &["nitro-nscr", "nitro-bg-render"],
        notes: "NITRO-System NSCR screens: text, affine, affine-extended and bitmap screen formats, composed with character and palette data into an RGBA image and built from entry data.",
    },
];
