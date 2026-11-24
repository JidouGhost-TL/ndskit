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
#![forbid(unsafe_code)]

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
        let h = nds_nitro::read_header(data)?;
        let s = h.signature;
        if s.is(&palette::SIG_NCLR) || s.is(&palette::SIG_NCPR) {
            PaletteFile::parse(data).map(Self::Palette)
        } else if s.is(&character::SIG_NCGR) || s.is(&character::SIG_NCBR) {
            CharacterFile::parse(data).map(Self::Character)
        } else if s.is(&screen::SIG_NSCR) {
            ScreenFile::parse(data).map(Self::Screen)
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
