//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "gfx.texture-object",
        category: Category::Gfx,
        crate_name: "nds-texobj",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &[],
        corpus_keys: &["texobj-object"],
        notes: "Name-tagged `TextureObject` records (one GX texture: texels, palette, optional second palette), decoded to RGBA and built from authored texel and palette bytes; the layout is corpus-inferred, not from a decompiled program.",
    },
    FormatEntry {
        id: "archive.texture-container",
        category: Category::Archive,
        crate_name: "nds-texobj",
        capabilities: caps::PRA,
        tier: 2,
        signatures: &[],
        corpus_keys: &["texobj-container"],
        notes: "Name-tagged container records (`TexturePack`, `TextureData`, `Texture Data`): an offset/size table of members, built from an authored member list; the layout is corpus-inferred, not from a decompiled program.",
    },
];
