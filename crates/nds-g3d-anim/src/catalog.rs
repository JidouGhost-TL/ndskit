//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[
    FormatEntry {
        id: "animation.bca0",
        category: Category::Animation,
        crate_name: "nds-g3d-anim",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["BCA0"],
        corpus_keys: &["g3d-bca0"],
        notes: "NITRO-System G3D joint (skeletal) SRT animation files (.nsbca), sampled per frame and exported as glTF 2.0 animation channels, built from authored joint tracks.",
    },
    FormatEntry {
        id: "animation.btp0",
        category: Category::Animation,
        crate_name: "nds-g3d-anim",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["BTP0"],
        corpus_keys: &["g3d-btp0"],
        notes: "NITRO-System G3D texture pattern animation files (.nsbtp), sampled per frame to JSON, built from authored pattern keys.",
    },
    FormatEntry {
        id: "animation.bta0",
        category: Category::Animation,
        crate_name: "nds-g3d-anim",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["BTA0"],
        corpus_keys: &["g3d-bta0"],
        notes: "NITRO-System G3D texture SRT animation files (.nsbta), sampled per frame to JSON, built from authored SRT keys.",
    },
    FormatEntry {
        id: "animation.bma0",
        category: Category::Animation,
        crate_name: "nds-g3d-anim",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["BMA0"],
        corpus_keys: &["g3d-bma0"],
        notes: "NITRO-System G3D material color animation files (.nsbma), sampled per frame to JSON, built from authored material color elements.",
    },
    FormatEntry {
        id: "animation.bva0",
        category: Category::Animation,
        crate_name: "nds-g3d-anim",
        capabilities: caps::PDRA,
        tier: 2,
        signatures: &["BVA0"],
        corpus_keys: &["g3d-bva0"],
        notes: "NITRO-System G3D visibility animation files (.nsbva), sampled per frame to JSON, built from authored visibility tracks.",
    },
];
