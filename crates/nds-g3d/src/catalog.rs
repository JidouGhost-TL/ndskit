//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "model.bmd0",
        category: Category::Model,
        crate_name: "nds-g3d",
        capabilities: caps::PDR,
        tier: 2,
        signatures: &["BMD0"],
        corpus_keys: &["g3d-bmd0"],
        notes: "NITRO-System G3D model files (.nsbmd): MDL0 models with nodes, Structure Byte Code, materials, shapes and envelope matrices, evaluated to bind-pose geometry and exported to glTF, with embedded TEX0 textures decoded to RGBA.",
    },
    FormatEntry {
        id: "gfx.btx0",
        category: Category::Gfx,
        crate_name: "nds-g3d",
        capabilities: caps::PDR,
        tier: 2,
        signatures: &["BTX0"],
        corpus_keys: &["g3d-btx0"],
        notes: "NITRO-System G3D texture files (.nsbtx): every texture format and texture/palette pairing decoded to RGBA.",
    },
];
