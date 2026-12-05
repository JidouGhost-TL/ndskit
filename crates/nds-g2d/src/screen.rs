//! NSCR screen data: the `SCRN` block.
//!
//! Source: `NNS_G2DRuntime-BinaryFormat.pdf` §9 and `g2d_Screen_data.h` —
//! `NNSG2dScreenData` (`screenWidth, screenHeight` in pixels, `colorMode`,
//! `screenFormat`, `szByte`, `rawData`). Entry formats come from NitroSDK
//! `nitro/gx/struct_2d.h`: text (and affine-extended) entries are `GXScrFmtText`
//! (`charName:10, HF:1, VF:1, colorPltt:4`), affine entries are `GXScrFmtAffine`
//! (`charName:8`), and the bitmap forms hold `GXScrFmt256Bmp` color numbers or
//! direct `GXRgb` colors. Text screens wider than 32 characters are stored in
//! hardware screen-block order; see [`ScreenLayout`].
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_pixel::tilemap::{ScreenBlockLayout, TextTilemapEntry};

use crate::error::{need, u16_at, u32_at, G2dError, Result};
use crate::frame::{parse_frame, stored, write_frame, Frame, RawBlock};
use nds_nitro::ParseOptions;

/// `NNS_G2D_BINFILE_SIG_SCRDATA`.
pub const SIG_NSCR: [u8; 4] = *b"NSCR";
/// `NNS_G2D_BINBLK_SIG_SCRDATA`.
pub const BLOCK_SCRN: [u8; 4] = *b"SCRN";
/// `NNS_G2D_NSCR_VER` 1.0.
pub const NSCR_VERSION: u16 = 0x0100;

const SCRN_HEADER: usize = 12;

/// `NNSG2dColorMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorMode {
    /// `NNS_G2D_SCREENCOLORMODE_16x16`: 4bpp characters, 16 palettes of 16.
    Color16x16,
    /// `NNS_G2D_SCREENCOLORMODE_256x1`: 8bpp characters, one 256-color palette.
    Color256x1,
    /// `NNS_G2D_SCREENCOLORMODE_256x16`: 8bpp characters, 16 extended palettes of 256.
    Color256x16,
}

impl ColorMode {
    pub fn from_u16(v: u16) -> Option<Self> {
        Some(match v {
            0 => Self::Color16x16,
            1 => Self::Color256x1,
            2 => Self::Color256x16,
            _ => return None,
        })
    }

    pub fn to_u16(self) -> u16 {
        match self {
            Self::Color16x16 => 0,
            Self::Color256x1 => 1,
            Self::Color256x16 => 2,
        }
    }
}

/// `NNSG2dScreenFormat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScreenFormat {
    /// `NNS_G2D_SCREENFORMAT_TEXT`: 16-bit `GXScrFmtText` entries.
    Text,
    /// `NNS_G2D_SCREENFORMAT_AFFINE`: 8-bit character names.
    Affine,
    /// `NNS_G2D_SCREENFORMAT_AFFINEEXT`: 16-bit `GXScrFmtText` entries (256×16 BG).
    AffineExt,
    /// `NNS_G2D_SCREENFORMAT_PLTBMP`: 8-bit color numbers per pixel.
    PaletteBitmap,
    /// `NNS_G2D_SCREENFORMAT_DCBMP`: 16-bit direct colors per pixel.
    DirectBitmap,
}

impl ScreenFormat {
    pub fn from_u16(v: u16) -> Option<Self> {
        Some(match v {
            0 => Self::Text,
            1 => Self::Affine,
            2 => Self::AffineExt,
            3 => Self::PaletteBitmap,
            4 => Self::DirectBitmap,
            _ => return None,
        })
    }

    pub fn to_u16(self) -> u16 {
        match self {
            Self::Text => 0,
            Self::Affine => 1,
            Self::AffineExt => 2,
            Self::PaletteBitmap => 3,
            Self::DirectBitmap => 4,
        }
    }

    /// True for the character-based formats (as opposed to the bitmap ones).
    pub fn is_character_based(self) -> bool {
        matches!(self, Self::Text | Self::Affine | Self::AffineExt)
    }
}

/// Order of the entries of a text screen wider than 32 characters. Converter output
/// stores them the way the hardware maps a text BG (Programming Manual, text BG
/// address mapping), so `NNS_G2dBGSetup` can copy them straight to VRAM: 32×32-character
/// screen blocks of 2 KB, row-major within and between blocks; a last band shorter than
/// 32 rows holds blocks of its own height. Every wide screen checked in the corpus
/// (512 to 4864 pixels wide) renders correctly only in this order. Affine screens and
/// screens up to 32 characters wide are plain row-major.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScreenLayout {
    /// Row-major, `width / 8` entries per row.
    Linear,
    /// 32×32-character blocks, row-major within and between blocks.
    Blocks,
}

/// A decoded `GXScrFmtText` entry (text and affine-extended screens).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ScreenEntry {
    /// Character name (bits 0–9).
    pub char_name: u16,
    /// Horizontal flip (bit 10).
    pub h_flip: bool,
    /// Vertical flip (bit 11).
    pub v_flip: bool,
    /// Color palette number (bits 12–15).
    pub palette: u8,
}

impl ScreenEntry {
    /// `GX_SCRFMT_TEXT` fields of a stored entry.
    pub fn from_u16(v: u16) -> Self {
        let e = TextTilemapEntry::from_raw(v);
        Self {
            char_name: e.tile,
            h_flip: e.h_flip,
            v_flip: e.v_flip,
            palette: e.palette,
        }
    }

    /// `GX_SCRFMT_TEXT(pltt, vf, hf, name)`.
    pub fn to_u16(self) -> u16 {
        TextTilemapEntry {
            tile: self.char_name,
            h_flip: self.h_flip,
            v_flip: self.v_flip,
            palette: self.palette,
        }
        .to_raw()
    }
}

/// `NNSG2dScreenData`: the `SCRN` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenData {
    /// `screenWidth` in pixels.
    pub width: u16,
    /// `screenHeight` in pixels.
    pub height: u16,
    pub color_mode: ColorMode,
    pub format: ScreenFormat,
    /// `rawData`, `szByte` long.
    pub data: Vec<u8>,
    /// Bytes after `rawData` up to the end of the block.
    pub tail: Vec<u8>,
}

impl ScreenData {
    /// A text or affine-extended screen from entries (row-major, `width / 8` per row).
    pub fn from_entries(
        width: u16,
        height: u16,
        color_mode: ColorMode,
        format: ScreenFormat,
        entries: &[ScreenEntry],
    ) -> Self {
        Self {
            width,
            height,
            color_mode,
            format,
            data: entries
                .iter()
                .flat_map(|e| e.to_u16().to_le_bytes())
                .collect(),
            tail: Vec::new(),
        }
    }

    /// Width in characters.
    pub fn width_chars(&self) -> usize {
        self.width as usize / 8
    }

    /// Height in characters.
    pub fn height_chars(&self) -> usize {
        self.height as usize / 8
    }

    /// Bytes per entry (character formats) or pixel (bitmap formats).
    pub fn unit_bytes(&self) -> usize {
        match self.format {
            ScreenFormat::Affine | ScreenFormat::PaletteBitmap => 1,
            _ => 2,
        }
    }

    /// Number of units (entries or pixels) the dimensions describe.
    pub fn expected_units(&self) -> usize {
        if self.format.is_character_based() {
            self.width_chars() * self.height_chars()
        } else {
            self.width as usize * self.height as usize
        }
    }

    /// Text / affine-extended entries; affine names are widened with no flip or palette.
    /// Empty for bitmap screens.
    pub fn entries(&self) -> Vec<ScreenEntry> {
        match self.format {
            ScreenFormat::Text | ScreenFormat::AffineExt => self
                .data
                .chunks_exact(2)
                .map(|c| ScreenEntry::from_u16(u16::from_le_bytes([c[0], c[1]])))
                .collect(),
            ScreenFormat::Affine => self
                .data
                .iter()
                .map(|&n| ScreenEntry {
                    char_name: n as u16,
                    ..Default::default()
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Index in `data` of the entry for character position (`x`, `y`) under `layout`.
    /// In block order a final band shorter than 32 rows holds 32-wide blocks of its
    /// own height.
    pub fn entry_index(&self, x: usize, y: usize, layout: ScreenLayout) -> usize {
        let (wc, hc) = (self.width_chars(), self.height_chars());
        match layout {
            ScreenLayout::Blocks if wc > 32 => {
                ScreenBlockLayout::new(wc as u32, hc as u32)
                    .ok()
                    .and_then(|l| l.index(x as u32, y as u32))
                    .unwrap_or_else(|| y * wc + x)
            }
            _ => y * wc + x,
        }
    }

    /// The entry order of this screen: [`ScreenLayout::Blocks`] for text screens wider
    /// than 32 characters, [`ScreenLayout::Linear`] otherwise.
    pub fn layout(&self) -> ScreenLayout {
        if self.format == ScreenFormat::Text && self.width_chars() > 32 {
            ScreenLayout::Blocks
        } else {
            ScreenLayout::Linear
        }
    }

    /// The entry at character position (`x`, `y`), stored in `layout` order.
    pub fn entry_at(&self, x: usize, y: usize, layout: ScreenLayout) -> Option<ScreenEntry> {
        if x >= self.width_chars() || !self.format.is_character_based() {
            return None;
        }
        let i = self.entry_index(x, y, layout);
        match self.format {
            ScreenFormat::Affine => self.data.get(i).map(|&n| ScreenEntry {
                char_name: n as u16,
                ..Default::default()
            }),
            _ => self
                .data
                .get(i * 2..i * 2 + 2)
                .map(|c| ScreenEntry::from_u16(u16::from_le_bytes([c[0], c[1]]))),
        }
    }

    /// The entry at character position (`x`, `y`) in row-major (linear) order.
    pub fn entry(&self, x: usize, y: usize) -> Option<ScreenEntry> {
        self.entry_at(x, y, ScreenLayout::Linear)
    }

    fn parse(payload: &[u8]) -> Result<Self> {
        need("SCRN", payload, SCRN_HEADER)?;
        let width = u16_at(payload, 0);
        let height = u16_at(payload, 2);
        let raw_cm = u16_at(payload, 4);
        let color_mode = ColorMode::from_u16(raw_cm).ok_or(G2dError::Field {
            what: "SCRN colorMode",
            value: raw_cm as u64,
        })?;
        let raw_sf = u16_at(payload, 6);
        let format = ScreenFormat::from_u16(raw_sf).ok_or(G2dError::Field {
            what: "SCRN screenFormat",
            value: raw_sf as u64,
        })?;
        let size = u32_at(payload, 8) as usize;
        let end = SCRN_HEADER
            .checked_add(size)
            .filter(|&e| e <= payload.len())
            .ok_or(G2dError::Field {
                what: "SCRN szByte",
                value: size as u64,
            })?;
        let s = Self {
            width,
            height,
            color_mode,
            format,
            data: payload[SCRN_HEADER..end].to_vec(),
            tail: payload[end..].to_vec(),
        };
        if format.is_character_based() && (!width.is_multiple_of(8) || !height.is_multiple_of(8)) {
            return Err(G2dError::Field {
                what: "SCRN size not in whole characters",
                value: ((width as u64) << 16) | height as u64,
            });
        }
        if s.expected_units() * s.unit_bytes() != size {
            return Err(G2dError::Field {
                what: "SCRN szByte does not match the screen size",
                value: size as u64,
            });
        }
        Ok(s)
    }

    fn payload(&self) -> Vec<u8> {
        let mut p = Vec::with_capacity(SCRN_HEADER + self.data.len() + self.tail.len());
        p.extend_from_slice(&self.width.to_le_bytes());
        p.extend_from_slice(&self.height.to_le_bytes());
        p.extend_from_slice(&self.color_mode.to_u16().to_le_bytes());
        p.extend_from_slice(&self.format.to_u16().to_le_bytes());
        p.extend_from_slice(&(self.data.len() as u32).to_le_bytes());
        p.extend_from_slice(&self.data);
        p.extend_from_slice(&self.tail);
        p
    }
}

/// One block of a screen file, in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenBlock {
    Screen(ScreenData),
    Other(RawBlock),
}

/// An NSCR file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenFile {
    pub frame: Frame,
    pub blocks: Vec<ScreenBlock>,
}

impl ScreenFile {
    /// A new NSCR holding one screen.
    pub fn new(screen: ScreenData) -> Self {
        Self {
            frame: Frame::new(SIG_NSCR, NSCR_VERSION),
            blocks: vec![ScreenBlock::Screen(screen)],
        }
    }

    /// Parse an NSCR file: exactly one `SCRN`, other blocks kept as bytes.
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::parse_with(data, &ParseOptions::strict())
    }

    /// [`Self::parse`] with opt-in framing relaxations
    /// ([`ParseOptions::with_zero_byte_order`], [`ParseOptions::with_missing_blocks`]).
    /// The accepted variant is kept in [`Frame`] and written back.
    pub fn parse_with(data: &[u8], options: &ParseOptions) -> Result<Self> {
        let (mut frame, file) = parse_frame(data, &[&SIG_NSCR], options)?;
        let last = file.blocks.len().saturating_sub(1);
        let mut blocks = Vec::with_capacity(file.blocks.len());
        let mut have = false;
        for (i, b) in file.blocks.iter().enumerate() {
            if b.kind.is(&BLOCK_SCRN) {
                if have {
                    return Err(G2dError::DuplicateBlock("SCRN"));
                }
                have = true;
                let mut payload = b.payload.clone();
                // A last block whose `szByte` runs past the block: the block size was
                // written short, and the entries are the bytes that follow.
                if i == last && payload.len() >= SCRN_HEADER {
                    let end = SCRN_HEADER + u32_at(&payload, 8) as usize;
                    if end > payload.len() {
                        let extra = end - payload.len();
                        frame.absorb(&mut payload, extra, b.size);
                    }
                }
                blocks.push(ScreenBlock::Screen(ScreenData::parse(&payload)?));
            } else {
                blocks.push(ScreenBlock::Other(RawBlock {
                    kind: b.kind,
                    payload: b.payload.clone(),
                }));
            }
        }
        if !have {
            return Err(G2dError::MissingBlock("SCRN"));
        }
        Ok(Self { frame, blocks })
    }

    /// Write the file back. Byte-identical to the parsed input.
    pub fn to_bytes(&self) -> Vec<u8> {
        let blocks: Vec<_> = self
            .blocks
            .iter()
            .map(|b| match b {
                ScreenBlock::Screen(s) => (stored(&BLOCK_SCRN), s.payload()),
                ScreenBlock::Other(r) => (r.kind, r.payload.clone()),
            })
            .collect();
        write_frame(&self.frame, &blocks)
    }

    /// The screen data (the `SCRN` block).
    pub fn screen(&self) -> &ScreenData {
        self.blocks
            .iter()
            .find_map(|b| match b {
                ScreenBlock::Screen(s) => Some(s),
                _ => None,
            })
            .expect("parsed screen files hold a SCRN block")
    }

    /// User extension, label and unknown blocks.
    pub fn other_blocks(&self) -> impl Iterator<Item = &RawBlock> {
        self.blocks.iter().filter_map(|b| match b {
            ScreenBlock::Other(r) => Some(r),
            _ => None,
        })
    }
}
