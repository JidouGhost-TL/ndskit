//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[FormatEntry {
    id: "archive.narc",
    category: Category::Archive,
    crate_name: "nds-narc",
    capabilities: caps::PREA,
    tier: 2,
    signatures: &["NARC"],
    corpus_keys: &["nitro-narc", "nitro-narc-blz"],
    notes: "NITRO-System NARC archive: file allocation and name tables plus file images, written back byte-identically, repacked with replaced files under the detected or canonical layout, and built fresh from paths and data.",
}];
