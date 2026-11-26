//! NITRO-System G2D image formats.
//!
//! - [`PaletteFile`]: NCLR (and the older NCPR) palettes: plain, extended and
//!   `PCMP`-compressed palette tables.
//! - [`CharacterFile`]: NCGR / NCBR character data: 4bpp or 8bpp, 1D or 2D mapping,
//!   character or bitmap pixel order, the VRAM-transfer flag and the `CPOS` block.
//! - [`ScreenFile`]: NSCR screens: text, affine, affine-extended and the bitmap forms.
//!
//! Every file keeps its framing, user blocks (`UEXT`, `LABL`), unknown blocks, padding
//! and slack, so `to_bytes()` reproduces the parsed input exactly. [`render`] turns the
//! models into RGBA images (palette swatch, character sheet, composed screen) and PNG.
//!
//! Sources: NITRO-System `NNS_G2DRuntime-BinaryFormat.pdf`, `g2dcvtr_Manual.pdf`,
//! `nnsys/g2d/fmt/g2d_{Character,Screen,Common}_data.h`, and NitroSDK
//! `nitro/gx/{struct_2d,gx,g3}.h` for the hardware pixel and screen formats. Framing is
//! [`nds_nitro`].
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(all(test, not(feature = "std")))]
extern crate std;

/// `alloc` names the `std` prelude would otherwise provide.
#[allow(unused_imports)]
mod prelude {
    pub(crate) use alloc::borrow::ToOwned;
    pub(crate) use alloc::boxed::Box;
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
    #[cfg(feature = "std")]
    pub(crate) use std::collections::{HashMap, HashSet};
    #[cfg(not(feature = "std"))]
    pub(crate) use alloc::collections::{BTreeMap as HashMap, BTreeSet as HashSet};
}
#[allow(unused_imports)]
use prelude::*;

pub mod catalog;
pub mod character;
mod error;
pub mod frame;
pub mod palette;
pub mod render;
pub mod screen;

pub use character::{
    Bpp, CharacterBlock, CharacterData, CharacterFile, CharacterLayout, CharacterPos, Mapping,
};
pub use error::{G2dError, Result};
pub use formatkit_core::Image;
pub use nds_nitro::ParseOptions;

/// The framing variants found in shipped G2D image files beyond the documented rule,
/// for a second parse after the strict one fails: the zero byte-order mark
/// ([`nds_nitro::BYTE_ORDER_MARK_ZERO`], version 1.0 files), the swapped mark
/// ([`nds_nitro::BYTE_ORDER_MARK_SWAPPED`], the bytes `FE FF`) and declared trailing
/// blocks that are absent. Each is kept in [`Frame`] and written back exactly.
pub fn lenient_options() -> ParseOptions {
    ParseOptions::strict()
        .with_zero_byte_order()
        .with_swapped_byte_order()
        .with_missing_blocks()
}
pub use frame::{Frame, RawBlock};
pub use palette::{PaletteBlock, PaletteCompressInfo, PaletteData, PaletteFile};
pub use render::{
    blit_char, color_rgba, palette_swatch, render_char, render_character_sheet, render_palette,
    render_screen, render_screen_with_layout, to_png, CharRgba, PaletteOptions, Rendered,
    SheetOptions,
};
pub use screen::{
    ColorMode, ScreenBlock, ScreenData, ScreenEntry, ScreenFile, ScreenFormat, ScreenLayout,
};

/// `GXTexFmt` (NitroSDK `nitro/gx/g3.h`), used for palette `fmt` and character
/// `pixelFmt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TexFmt {
    /// `GX_TEXFMT_NONE` (0).
    None,
    /// `GX_TEXFMT_A3I5` (1).
    A3I5,
    /// `GX_TEXFMT_PLTT4` (2).
    Pltt4,
    /// `GX_TEXFMT_PLTT16` (3).
    Pltt16,
    /// `GX_TEXFMT_PLTT256` (4).
    Pltt256,
    /// `GX_TEXFMT_COMP4x4` (5).
    Comp4x4,
    /// `GX_TEXFMT_A5I3` (6).
    A5I3,
    /// `GX_TEXFMT_DIRECT` (7).
    Direct,
    /// Any other stored value.
    Other(u32),
}

impl TexFmt {
    pub fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::None,
            1 => Self::A3I5,
            2 => Self::Pltt4,
            3 => Self::Pltt16,
            4 => Self::Pltt256,
            5 => Self::Comp4x4,
            6 => Self::A5I3,
            7 => Self::Direct,
            v => Self::Other(v),
        }
    }

    pub fn to_u32(self) -> u32 {
        match self {
            Self::None => 0,
            Self::A3I5 => 1,
            Self::Pltt4 => 2,
            Self::Pltt16 => 3,
            Self::Pltt256 => 4,
            Self::Comp4x4 => 5,
            Self::A5I3 => 6,
            Self::Direct => 7,
            Self::Other(v) => v,
        }
    }
}

/// Any G2D image file, chosen by signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum G2dFile {
    Palette(PaletteFile),
    Character(CharacterFile),
    Screen(ScreenFile),
}

impl G2dFile {
    /// Parse by signature: NCLR/NCPR, NCGR/NCBR or NSCR.
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::parse_with(data, &ParseOptions::strict())
    }

    /// [`G2dFile::parse`] with opt-in framing relaxations (see [`lenient_options`]).
    pub fn parse_with(data: &[u8], options: &ParseOptions) -> Result<Self> {
        // Sniff the signature under any mark; the format parser applies `options`.
        let s = nds_nitro::read_header_allowing(
            data,
            &[data
                .get(4..6)
                .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))],
        )?
        .signature;
        if s.is(&palette::SIG_NCLR) || s.is(&palette::SIG_NCPR) {
            PaletteFile::parse_with(data, options).map(Self::Palette)
        } else if s.is(&character::SIG_NCGR) || s.is(&character::SIG_NCBR) {
            CharacterFile::parse_with(data, options).map(Self::Character)
        } else if s.is(&screen::SIG_NSCR) {
            ScreenFile::parse_with(data, options).map(Self::Screen)
        } else {
            Err(G2dError::Signature(s))
        }
    }

    /// Write the file back.
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::Palette(f) => f.to_bytes(),
            Self::Character(f) => f.to_bytes(),
            Self::Screen(f) => f.to_bytes(),
        }
    }
}
