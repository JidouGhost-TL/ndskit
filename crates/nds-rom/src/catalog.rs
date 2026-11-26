//! Capability records for `formatkit.capabilities.v1` (see `nds-catalog`).
#[allow(unused_imports)]
use crate::prelude::*;
use nds_catalog::{caps, Category, FormatEntry};

pub const FORMATS: &[FormatEntry] = &[FormatEntry {
    id: "rom.header",
    category: Category::Rom,
    crate_name: "nds-rom",
    capabilities: caps::P,
    tier: 2,
    signatures: &[],
    corpus_keys: &["rom-header"],
    notes: "Fixed 0x200-byte cartridge header: binaries, FAT/FNT/overlay table pointers, both CRC-16 checksums and release identity, with damaged checksums reported rather than rejected.",
}];
