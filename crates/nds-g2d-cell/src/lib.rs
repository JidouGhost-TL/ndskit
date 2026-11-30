//! NITRO-System G2D sprite and animation data: NCER (cells), NANR (cell animation),
//! NMCR (multi-cells), NMAR (multi-cell animation) and NENR (entities).
//!
//! Sources (official only): NITRO-System `docs/G2D/NNS_G2DRuntime-BinaryFormat.pdf`
//! (chapters 3, 4, 7, 8), `g2dcvtr_Manual.pdf`, `BuildNENR_Manual.pdf`, and the headers
//! `nnsys/g2d/fmt/g2d_{Cell,Anim,MultiCell,Entity,Common,SRTControl,Vec}_data.h`; OAM
//! attribute bit layout from NitroSDK `include/nitro/gx/g2_oam.h`.
//!
//! Each file is the common NITRO-System framing ([`nds_nitro`]) around one bank block
//! (`CEBK`, `ABNK`, `MCBK`, `ENBK`) plus the optional common `LABL` (name label) and
//! `UEXT` (user extension) blocks. The bank is a pointer graph whose "pointers" are
//! byte offsets stored in the file (BinaryFormat §2.3). The typed models keep those
//! offsets, and every byte no structure claims is kept as a [`Gap`], so
//! [`G2dFile::to_bytes`] reproduces the input exactly; the `relayout` methods recompute
//! offsets in the converter's packed order for authored data.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(all(test, not(feature = "std")))]
extern crate std;

/// `alloc` names the `std` prelude would otherwise provide.
#[allow(unused_imports)]
mod prelude {
    #[cfg(not(feature = "std"))]
    pub(crate) use crate::float::FloatExt;
    pub(crate) use alloc::borrow::ToOwned;
    pub(crate) use alloc::boxed::Box;
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
}
#[allow(unused_imports)]
use prelude::*;

mod float;

mod anim;
pub mod catalog;
mod cell;
mod entity;
mod file;
pub mod json;
mod label;
mod layout;
mod multicell;
mod oam;
pub mod objchar;
pub mod render;
mod userex;

pub use anim::{
    AnimBank, AnimElement, AnimFrame, AnimSequence, AnimType, FrameContent, PlayMode, Srt,
};
pub use cell::{BoundingRect, Cell, CellBank, MappingMode, VramTransfer, VramTransferCell};
pub use entity::{Entity, EntityBank, EntityType};
pub use file::{Bank, FileBlock, G2dFile};
pub use label::LabelBlock;
pub use layout::Gap;
pub use multicell::{McPlayMode, MultiCell, MultiCellBank, MultiCellNode};
pub use nds_nitro::{BlockSizes, ParseOptions};
pub use oam::{OamAttr, ObjEffect, ObjMode};
pub use userex::{AnimAttrBank, AnimFrameAttr, AnimSequenceAttr, CellAttrBank, UserExBlock};

use core::fmt;

/// NCER file.
pub type Ncer = G2dFile<CellBank>;
/// NANR or NMAR file (same layout; `animType` differs).
pub type Nanr = G2dFile<AnimBank>;
/// NMCR file.
pub type Nmcr = G2dFile<MultiCellBank>;
/// NENR file.
pub type Nenr = G2dFile<EntityBank>;

/// Ceiling on any element count read from a header (all counts are `u16` anyway).
pub(crate) const MAX_COUNT: usize = 0x1_0000;

/// Data that does not follow the format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The common framing is malformed.
    Nitro(nds_nitro::NitroError),
    /// A structure runs past the end of its block.
    OutOfBounds {
        what: &'static str,
        offset: usize,
        len: usize,
        size: usize,
    },
    /// Offset arithmetic overflowed.
    Offset { what: &'static str, offset: u32 },
    /// A field holds a value the format does not define.
    Invalid { what: &'static str, value: u32 },
    /// A required block is missing, or a block appears twice.
    Blocks(&'static str),
    /// A count or size exceeds the safety ceiling.
    Limit { what: &'static str, value: usize },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nitro(e) => write!(f, "{e}"),
            Self::OutOfBounds {
                what,
                offset,
                len,
                size,
            } => write!(
                f,
                "{what}: {len} bytes at {offset:#x} exceed block size {size:#x}"
            ),
            Self::Offset { what, offset } => write!(f, "{what}: offset {offset:#x} overflows"),
            Self::Invalid { what, value } => write!(f, "{what}: invalid value {value:#x}"),
            Self::Blocks(m) => write!(f, "block structure: {m}"),
            Self::Limit { what, value } => write!(f, "{what}: {value} exceeds limit"),
        }
    }
}

impl core::error::Error for Error {}

impl From<nds_nitro::NitroError> for Error {
    fn from(e: nds_nitro::NitroError) -> Self {
        Self::Nitro(e)
    }
}

pub type Result<T> = core::result::Result<T, Error>;

/// Parse an NCER file (strict framing).
pub fn parse_ncer(data: &[u8]) -> Result<Ncer> {
    parse_ncer_with(data, &ParseOptions::strict())
}

/// Parse an NANR file (every sequence must be a cell animation; strict framing).
pub fn parse_nanr(data: &[u8]) -> Result<Nanr> {
    parse_nanr_with(data, &ParseOptions::strict())
}

/// Parse an NMAR file (every sequence must be a multi-cell animation; strict framing).
pub fn parse_nmar(data: &[u8]) -> Result<Nanr> {
    parse_nmar_with(data, &ParseOptions::strict())
}

/// Parse an NMCR file (strict framing).
pub fn parse_nmcr(data: &[u8]) -> Result<Nmcr> {
    parse_nmcr_with(data, &ParseOptions::strict())
}

/// Parse an NENR file (strict framing).
pub fn parse_nenr(data: &[u8]) -> Result<Nenr> {
    parse_nenr_with(data, &ParseOptions::strict())
}

/// The framing variants found in shipped cell files beyond the documented rule, for a
/// second parse after the strict one fails: header-exclusive block sizes (with the early
/// converter's bank quirks) or a `fileSize` that leaves the block headers out, the zero
/// and swapped byte-order marks, declared trailing blocks that are absent, and unset
/// sizes (a one-block file whose `fileSize` and block `size` were never filled in). Any
/// relaxed parse also accepts `version` 0x0001 ([`EARLY_VERSION`]) and 0x1100
/// ([`ALT_VERSION`]). Each variant is kept
/// in the model and written back exactly.
pub fn lenient_options() -> ParseOptions {
    ParseOptions::strict()
        .with_lenient_block_sizes()
        .with_zero_byte_order()
        .with_swapped_byte_order()
        .with_missing_blocks()
        .with_unset_sizes()
}

/// `version` 0x0001, stored by early converters whose blocks follow the 1.0 layout
/// (corpus-derived; BinaryFormat documents only 1.0, `0x0100`). Accepted only by a
/// relaxed parse ([`lenient_options`]) and kept verbatim.
pub const EARLY_VERSION: u16 = 0x0001;

/// `version` 0x1100, stored by one converter family whose blocks follow the 1.0 layout
/// (corpus-derived). The runtime cell-bank loader in our decompiles finds the bank by
/// walking `dataBlocks` from `headerSize` and never reads `version`. Accepted only by a
/// relaxed parse ([`lenient_options`]) and kept verbatim.
pub const ALT_VERSION: u16 = 0x1100;

/// [`parse_ncer`] with opt-in framing relaxations (see [`G2dFile::parse_with`]).
pub fn parse_ncer_with(data: &[u8], options: &ParseOptions) -> Result<Ncer> {
    G2dFile::parse_with(data, *b"NCER", options)
}

/// [`parse_nanr`] with opt-in framing relaxations.
pub fn parse_nanr_with(data: &[u8], options: &ParseOptions) -> Result<Nanr> {
    let f: Nanr = G2dFile::parse_with(data, *b"NANR", options)?;
    f.bank.check_type(AnimType::Cell)?;
    Ok(f)
}

/// [`parse_nmar`] with opt-in framing relaxations.
pub fn parse_nmar_with(data: &[u8], options: &ParseOptions) -> Result<Nanr> {
    let f: Nanr = G2dFile::parse_with(data, *b"NMAR", options)?;
    f.bank.check_type(AnimType::MultiCell)?;
    Ok(f)
}

/// [`parse_nmcr`] with opt-in framing relaxations.
pub fn parse_nmcr_with(data: &[u8], options: &ParseOptions) -> Result<Nmcr> {
    G2dFile::parse_with(data, *b"NMCR", options)
}

/// [`parse_nenr`] with opt-in framing relaxations.
pub fn parse_nenr_with(data: &[u8], options: &ParseOptions) -> Result<Nenr> {
    G2dFile::parse_with(data, *b"NENR", options)
}
