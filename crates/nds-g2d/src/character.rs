//! NCGR / NCBR character data: the `CHAR` block and the optional `CPOS` character
//! position block.
//!
//! Source: `NNS_G2DRuntime-BinaryFormat.pdf` §5 and `g2d_Character_data.h` —
//! `NNSG2dCharacterData` (`H:u16, W:u16, pixelFmt:GXTexFmt, mapingType:GXOBJVRamModeChar,
//! characterFmt:u32, szByte:u32, pRawData:offset`) and `NNSG2dCharacterPosInfo`
//! (`srcPosX, srcPosY, srcW, srcH: u16`, in characters). The header declares `H` before
//! `W`; the PDF table lists them the other way round, and the header is what the
//! runtime reads.
//!
//! `characterFmt` packs `NNSG2dCharacterFmt` in bits 0–7 (`CHAR`: pixels ordered per
//! 8×8 character, `BMP`: pixels ordered per line) and the VRAM-transfer flag in bit 8
//! (`NNS_G2D_VRAMTRANSFERDATA_FLAG_SHIFT`). NCBR files (`-bmp`) carry the `NCGR`
//! signature with `characterFmt = BMP`.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::error::{need, u16_at, u32_at, G2dError, Result};
use crate::frame::{parse_frame, stored, write_frame, Frame, RawBlock};
use crate::TexFmt;
use nds_nitro::ParseOptions;

/// `NNS_G2D_BINFILE_SIG_CHARACTERDATA`.
pub const SIG_NCGR: [u8; 4] = *b"NCGR";
/// `NNS_G2D_BINFILE_EXT_CHARACTERDATA_BMP`, accepted should a file carry it as signature.
pub const SIG_NCBR: [u8; 4] = *b"NCBR";
/// `NNS_G2D_BINBLK_SIG_CHARACTERDATA`.
pub const BLOCK_CHAR: [u8; 4] = *b"CHAR";
/// `NNS_G2D_BINBLK_SIG_CHAR_POSITION`.
pub const BLOCK_CPOS: [u8; 4] = *b"CPOS";
/// NCGR version 1.1 (adds `CPOS`).
pub const NCGR_VERSION: u16 = 0x0101;
/// `NNS_G2D_1D_MAPPING_CHAR_SIZE`: `W`/`H` of 1D-mapped data.
pub const MAPPING_1D_CHAR_SIZE: u16 = 0xFFFF;
/// Bit 8 of `characterFmt`: data for VRAM-transfer animation (`-vta`).
pub const VRAM_TRANSFER_FLAG: u32 = 1 << 8;

const CHAR_HEADER: usize = 24;

/// `GXOBJVRamModeChar`: OBJ character mapping (register values of `DISPCNT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mapping {
    /// `GX_OBJVRAMMODE_CHAR_2D` (0): characters form a 2D sheet.
    Char2d,
    /// `GX_OBJVRAMMODE_CHAR_1D_32K` (`0x10`).
    Char1d32k,
    /// `GX_OBJVRAMMODE_CHAR_1D_64K` (`0x100010`).
    Char1d64k,
    /// `GX_OBJVRAMMODE_CHAR_1D_128K` (`0x200010`).
    Char1d128k,
    /// `GX_OBJVRAMMODE_CHAR_1D_256K` (`0x300010`).
    Char1d256k,
}

impl Mapping {
    pub fn from_u32(v: u32) -> Option<Self> {
        Some(match v {
            0 => Self::Char2d,
            0x10 => Self::Char1d32k,
            0x10_0010 => Self::Char1d64k,
            0x20_0010 => Self::Char1d128k,
            0x30_0010 => Self::Char1d256k,
            _ => return None,
        })
    }

    pub fn to_u32(self) -> u32 {
        match self {
            Self::Char2d => 0,
            Self::Char1d32k => 0x10,
            Self::Char1d64k => 0x10_0010,
            Self::Char1d128k => 0x20_0010,
            Self::Char1d256k => 0x30_0010,
        }
    }

    pub fn is_1d(self) -> bool {
        self != Self::Char2d
    }

    /// Byte step between character names in 1D mode (32 << n); 2D mode has none.
    pub fn boundary_bytes(self) -> Option<usize> {
        match self {
            Self::Char2d => None,
            Self::Char1d32k => Some(32),
            Self::Char1d64k => Some(64),
            Self::Char1d128k => Some(128),
            Self::Char1d256k => Some(256),
        }
    }
}

/// `NNSG2dCharacterFmt`: how pixels are ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CharacterLayout {
    /// `NNS_G2D_CHARACTER_FMT_CHAR`: per 8×8 character (2D engine).
    Character,
    /// `NNS_G2D_CHARACTER_FMT_BMP`: per pixel line (3D engine / NCBR).
    Bitmap,
}

/// Bits per pixel of a character pixel format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bpp {
    Four,
    Eight,
}

impl Bpp {
    /// Bytes in one 8×8 character.
    pub fn char_bytes(self) -> usize {
        match self {
            Self::Four => 32,
            Self::Eight => 64,
        }
    }
}

/// `NNSG2dCharacterData`: the `CHAR` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterData {
    /// `H`: height in characters, or `0xFFFF` for 1D mapping.
    pub height: u16,
    /// `W`: width in characters, or `0xFFFF` for 1D mapping.
    pub width: u16,
    /// `pixelFmt`: `PLTT16` (4bpp) or `PLTT256` (8bpp); `A3I5`/`A5I3` for translucent
    /// bitmap data ([`CharacterData::is_translucent`]).
    pub pixel_format: TexFmt,
    /// `mapingType`.
    pub mapping: Mapping,
    /// `characterFmt` as stored (layout in bits 0–7, VRAM-transfer flag in bit 8).
    pub character_format: u32,
    /// `szByte` as stored.
    pub size_bytes: u32,
    /// `pRawData`: offset of the pixels from the start of the structure (normally 24).
    pub data_offset: u32,
    /// Bytes between the 24-byte structure and `pRawData`.
    pub gap: Vec<u8>,
    /// Pixel data, `szByte` bytes.
    pub data: Vec<u8>,
    /// Bytes after the pixel data up to the end of the block.
    pub tail: Vec<u8>,
}

impl CharacterData {
    /// 2D-mapped character data of `width`×`height` characters.
    pub fn new_2d(
        width: u16,
        height: u16,
        bpp: Bpp,
        layout: CharacterLayout,
        data: Vec<u8>,
    ) -> Self {
        Self::with(width, height, bpp, Mapping::Char2d, layout, data)
    }

    /// 1D-mapped character data (`W` = `H` = `0xFFFF`).
    pub fn new_1d(bpp: Bpp, mapping: Mapping, data: Vec<u8>) -> Self {
        Self::with(
            MAPPING_1D_CHAR_SIZE,
            MAPPING_1D_CHAR_SIZE,
            bpp,
            mapping,
            CharacterLayout::Character,
            data,
        )
    }

    fn with(
        w: u16,
        h: u16,
        bpp: Bpp,
        mapping: Mapping,
        layout: CharacterLayout,
        data: Vec<u8>,
    ) -> Self {
        Self {
            height: h,
            width: w,
            pixel_format: match bpp {
                Bpp::Four => TexFmt::Pltt16,
                Bpp::Eight => TexFmt::Pltt256,
            },
            mapping,
            character_format: match layout {
                CharacterLayout::Character => 0,
                CharacterLayout::Bitmap => 1,
            },
            size_bytes: data.len() as u32,
            data_offset: CHAR_HEADER as u32,
            gap: Vec::new(),
            data,
            tail: Vec::new(),
        }
    }

    /// Bits per pixel. The translucent texture formats store one byte per pixel.
    pub fn bpp(&self) -> Bpp {
        match self.pixel_format {
            TexFmt::Pltt256 | TexFmt::A3I5 | TexFmt::A5I3 => Bpp::Eight,
            _ => Bpp::Four,
        }
    }

    /// True for bitmap data in a translucent texture format (`GX_TEXFMT_A3I5`: 3-bit
    /// alpha over a 5-bit color number; `GX_TEXFMT_A5I3`: 5-bit alpha over a 3-bit
    /// color number). The G2D format lists only `PLTT16`/`PLTT256`; these occur in
    /// bitmap-layout (NCBR) files from a non-SDK converter and are accepted for that
    /// layout only. [`CharacterData::char_indices`] returns the raw texel bytes.
    pub fn is_translucent(&self) -> bool {
        matches!(self.pixel_format, TexFmt::A3I5 | TexFmt::A5I3)
    }

    /// True for bitmap data in the direct-color texture format (`GX_TEXFMT_DIRECT`: one
    /// little-endian 16-bit color per texel, bit 15 the alpha bit). Like the translucent
    /// formats it occurs in bitmap-layout (NCBR) files only; there are no palette
    /// indices, so [`CharacterData::char_indices`] returns `None`.
    pub fn is_direct(&self) -> bool {
        self.pixel_format == TexFmt::Direct
    }

    /// Bytes one 8×8 character occupies in the data (128 for direct color).
    pub fn stored_char_bytes(&self) -> usize {
        if self.is_direct() {
            128
        } else {
            self.bpp().char_bytes()
        }
    }

    /// Pixel ordering from the low byte of `characterFmt`.
    pub fn layout(&self) -> CharacterLayout {
        if self.character_format & 0xFF == 1 {
            CharacterLayout::Bitmap
        } else {
            CharacterLayout::Character
        }
    }

    /// The VRAM-transfer flag (bit 8 of `characterFmt`).
    pub fn is_vram_transfer(&self) -> bool {
        self.character_format & VRAM_TRANSFER_FLAG != 0
    }

    /// Width and height in characters, when the data is 2D-mapped.
    pub fn size_in_chars(&self) -> Option<(usize, usize)> {
        if self.width == MAPPING_1D_CHAR_SIZE || self.height == MAPPING_1D_CHAR_SIZE {
            None
        } else {
            Some((self.width as usize, self.height as usize))
        }
    }

    /// True for a character-compressed set: 2D data whose `W`×`H` (the size of the
    /// source sheet, "in 2D map terms") hold more characters than `szByte` stores, where
    /// the stored data is a whole number of characters that are all distinct. The
    /// converter keeps one copy of each distinct character, so the data cannot fill the
    /// declared sheet; a screen or map addresses the characters by index. Character
    /// files are accepted in this form; any other short sheet is rejected.
    pub fn is_compressed_set(&self) -> bool {
        let Some((w, h)) = self.size_in_chars() else {
            return false;
        };
        let n = self.stored_char_bytes();
        if self.layout() != CharacterLayout::Character
            || self.data.is_empty()
            || !self.data.len().is_multiple_of(n)
            || self.data.len() >= w * h * n
        {
            return false;
        }
        #[cfg(feature = "std")]
        let mut seen = HashSet::with_capacity(self.data.len() / n);
        #[cfg(not(feature = "std"))]
        let mut seen = HashSet::new();
        self.data.chunks_exact(n).all(|c| seen.insert(c))
    }

    /// True when the declared 2D sheet (`W`×`H`) holds more characters than the data
    /// stores and the data is not a character-compressed set: a non-SDK writer quirk
    /// (fonts whose `W` counts one character more than `szByte` holds) accepted only by
    /// the relaxed reading. Characters are addressed by index; the sheet renders the
    /// characters present.
    pub fn sheet_exceeds_data(&self) -> bool {
        self.size_in_chars().is_some_and(|(w, h)| {
            w * h * self.stored_char_bytes() > self.data.len() && !self.is_compressed_set()
        })
    }

    /// Number of whole 8×8 characters in the data.
    pub fn char_count(&self) -> usize {
        self.data.len() / self.stored_char_bytes()
    }

    /// The 64 palette indices of character `index` (row-major within the character).
    /// For bitmap-layout data the character is cut from the bitmap, which needs a width:
    /// the 2D width when present, otherwise `bitmap_width_chars`.
    pub fn char_indices(
        &self,
        index: usize,
        bitmap_width_chars: Option<usize>,
    ) -> Option<[u8; 64]> {
        if self.is_direct() {
            return None;
        }
        let mut out = [0u8; 64];
        match self.layout() {
            CharacterLayout::Character => {
                let n = self.bpp().char_bytes();
                let src = self.data.get(index * n..index * n + n)?;
                unpack_row(src, self.bpp(), &mut out);
            }
            CharacterLayout::Bitmap => {
                let w = self
                    .size_in_chars()
                    .map(|(w, _)| w)
                    .or(bitmap_width_chars)?;
                if w == 0 {
                    return None;
                }
                let (cx, cy) = (index % w, index / w);
                let row_bytes = w * self.bpp().char_bytes() / 8;
                let px_bytes = self.bpp().char_bytes() / 8;
                for y in 0..8 {
                    let o = (cy * 8 + y) * row_bytes + cx * px_bytes;
                    let src = self.data.get(o..o + px_bytes)?;
                    unpack_row(src, self.bpp(), &mut out[y * 8..y * 8 + 8]);
                }
            }
        }
        Some(out)
    }

    /// `relaxed`: accept a 2D sheet whose `W`×`H` holds more characters than `szByte`
    /// stores although the data is not a character-compressed set (see
    /// [`Self::sheet_exceeds_data`]), when the data is a whole number of characters.
    fn parse(payload: &[u8], relaxed: bool) -> Result<Self> {
        need("CHAR", payload, CHAR_HEADER)?;
        let height = u16_at(payload, 0);
        let width = u16_at(payload, 2);
        let pixel_format = TexFmt::from_u32(u32_at(payload, 4));
        let raw_mapping = u32_at(payload, 8);
        let mapping = Mapping::from_u32(raw_mapping).ok_or(G2dError::Field {
            what: "CHAR mapingType",
            value: raw_mapping as u64,
        })?;
        let character_format = u32_at(payload, 12);
        if character_format & 0xFF > 1 {
            return Err(G2dError::Field {
                what: "CHAR characterFmt",
                value: character_format as u64,
            });
        }
        // G2D documents PLTT16 and PLTT256 only. Bitmap-layout data (texture data for
        // the 3D engine) also occurs with the translucent one-byte texture formats.
        let bitmap = character_format & 0xFF == 1;
        let ok = match pixel_format {
            TexFmt::Pltt16 | TexFmt::Pltt256 => true,
            TexFmt::A3I5 | TexFmt::A5I3 | TexFmt::Direct => bitmap,
            _ => false,
        };
        if !ok {
            return Err(G2dError::Field {
                what: "CHAR pixelFmt",
                value: pixel_format.to_u32() as u64,
            });
        }
        let size_bytes = u32_at(payload, 16);
        let data_offset = u32_at(payload, 20);
        let off = data_offset as usize;
        if off < CHAR_HEADER || off > payload.len() {
            return Err(G2dError::Field {
                what: "CHAR pRawData",
                value: data_offset as u64,
            });
        }
        let end = off
            .checked_add(size_bytes as usize)
            .filter(|&e| e <= payload.len())
            .ok_or(G2dError::Field {
                what: "CHAR szByte",
                value: size_bytes as u64,
            })?;
        let c = Self {
            height,
            width,
            pixel_format,
            mapping,
            character_format,
            size_bytes,
            data_offset,
            gap: payload[CHAR_HEADER..off].to_vec(),
            data: payload[off..end].to_vec(),
            tail: payload[end..].to_vec(),
        };
        // 1D data must say so; 2D data must cover its declared sheet.
        let one_d = width == MAPPING_1D_CHAR_SIZE || height == MAPPING_1D_CHAR_SIZE;
        if one_d && (width != height) {
            return Err(G2dError::Field {
                what: "CHAR W/H (1D)",
                value: ((width as u64) << 16) | height as u64,
            });
        }
        if let Some((w, h)) = c.size_in_chars() {
            let sheet = w * h * c.stored_char_bytes();
            let whole = !c.data.is_empty() && c.data.len().is_multiple_of(c.stored_char_bytes());
            if sheet > c.data.len() && !c.is_compressed_set() && !(relaxed && whole) {
                return Err(G2dError::Field {
                    what: "CHAR W*H exceeds szByte",
                    value: sheet as u64,
                });
            }
        }
        Ok(c)
    }

    fn payload(&self) -> Vec<u8> {
        let mut p =
            Vec::with_capacity(CHAR_HEADER + self.gap.len() + self.data.len() + self.tail.len());
        p.extend_from_slice(&self.height.to_le_bytes());
        p.extend_from_slice(&self.width.to_le_bytes());
        p.extend_from_slice(&self.pixel_format.to_u32().to_le_bytes());
        p.extend_from_slice(&self.mapping.to_u32().to_le_bytes());
        p.extend_from_slice(&self.character_format.to_le_bytes());
        p.extend_from_slice(&self.size_bytes.to_le_bytes());
        p.extend_from_slice(&self.data_offset.to_le_bytes());
        p.extend_from_slice(&self.gap);
        p.extend_from_slice(&self.data);
        p.extend_from_slice(&self.tail);
        p
    }
}

pub(crate) fn unpack_row(src: &[u8], bpp: Bpp, out: &mut [u8]) {
    match bpp {
        Bpp::Four => {
            let _ =
                formatkit_pixel::unpack_4bpp_into(src, formatkit_pixel::NibbleOrder::LowFirst, out);
        }
        Bpp::Eight => out.copy_from_slice(&src[..out.len()]),
    }
}

/// `NNSG2dCharacterPosInfo`: the source rectangle (in characters) a `-cr/` conversion
/// extracted the data from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharacterPos {
    pub src_x: u16,
    pub src_y: u16,
    pub src_w: u16,
    pub src_h: u16,
}

impl CharacterPos {
    fn parse(payload: &[u8]) -> Result<(Self, Vec<u8>)> {
        need("CPOS", payload, 8)?;
        Ok((
            Self {
                src_x: u16_at(payload, 0),
                src_y: u16_at(payload, 2),
                src_w: u16_at(payload, 4),
                src_h: u16_at(payload, 6),
            },
            payload[8..].to_vec(),
        ))
    }

    fn payload(&self, tail: &[u8]) -> Vec<u8> {
        let mut p = Vec::with_capacity(8 + tail.len());
        for v in [self.src_x, self.src_y, self.src_w, self.src_h] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(tail);
        p
    }
}

/// One block of a character file, in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CharacterBlock {
    Character(CharacterData),
    /// The position block and any bytes after its 8-byte structure.
    Position(CharacterPos, Vec<u8>),
    Other(RawBlock),
}

/// An NCGR (or NCBR) file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterFile {
    pub frame: Frame,
    pub blocks: Vec<CharacterBlock>,
}

impl CharacterFile {
    /// A new NCGR holding one `CHAR` block (and a `CPOS` block when given).
    pub fn new(chars: CharacterData, pos: Option<CharacterPos>) -> Self {
        let mut blocks = vec![CharacterBlock::Character(chars)];
        blocks.extend(pos.map(|p| CharacterBlock::Position(p, Vec::new())));
        Self {
            frame: Frame::new(SIG_NCGR, NCGR_VERSION),
            blocks,
        }
    }

    /// Parse an NCGR/NCBR file: exactly one `CHAR`, at most one `CPOS`, other blocks kept.
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::parse_with(data, &ParseOptions::strict())
    }

    /// [`Self::parse`] with opt-in framing relaxations
    /// ([`ParseOptions::with_zero_byte_order`], [`ParseOptions::with_missing_blocks`]).
    /// The accepted variant is kept in [`Frame`] and written back.
    pub fn parse_with(data: &[u8], options: &ParseOptions) -> Result<Self> {
        let (mut frame, file) = parse_frame(data, &[&SIG_NCGR, &SIG_NCBR], options)?;
        let last = file.blocks.len().saturating_sub(1);
        let mut blocks = Vec::with_capacity(file.blocks.len());
        let (mut have_char, mut have_cpos) = (false, false);
        for (i, b) in file.blocks.iter().enumerate() {
            if b.kind.is(&BLOCK_CHAR) {
                if have_char {
                    return Err(G2dError::DuplicateBlock("CHAR"));
                }
                have_char = true;
                let mut payload = b.payload.clone();
                // A last block whose `szByte` runs past the block: the block size was
                // written short, and the pixels are the bytes that follow.
                if i == last && payload.len() >= CHAR_HEADER {
                    let end = u32_at(&payload, 20) as usize + u32_at(&payload, 16) as usize;
                    if end > payload.len() {
                        let extra = end - payload.len();
                        frame.absorb(&mut payload, extra, b.size);
                    }
                }
                blocks.push(CharacterBlock::Character(CharacterData::parse(
                    &payload,
                    !options.is_strict(),
                )?));
            } else if b.kind.is(&BLOCK_CPOS) {
                if have_cpos {
                    return Err(G2dError::DuplicateBlock("CPOS"));
                }
                have_cpos = true;
                let (p, tail) = CharacterPos::parse(&b.payload)?;
                blocks.push(CharacterBlock::Position(p, tail));
            } else {
                blocks.push(CharacterBlock::Other(RawBlock {
                    kind: b.kind,
                    payload: b.payload.clone(),
                }));
            }
        }
        if !have_char {
            return Err(G2dError::MissingBlock("CHAR"));
        }
        Ok(Self { frame, blocks })
    }

    /// Write the file back. Byte-identical to the parsed input.
    pub fn to_bytes(&self) -> Vec<u8> {
        let blocks: Vec<_> = self
            .blocks
            .iter()
            .map(|b| match b {
                CharacterBlock::Character(c) => (stored(&BLOCK_CHAR), c.payload()),
                CharacterBlock::Position(p, t) => (stored(&BLOCK_CPOS), p.payload(t)),
                CharacterBlock::Other(r) => (r.kind, r.payload.clone()),
            })
            .collect();
        write_frame(&self.frame, &blocks)
    }

    /// The character data (the `CHAR` block).
    pub fn characters(&self) -> &CharacterData {
        self.blocks
            .iter()
            .find_map(|b| match b {
                CharacterBlock::Character(c) => Some(c),
                _ => None,
            })
            .expect("parsed character files hold a CHAR block")
    }

    /// Mutable character data.
    pub fn characters_mut(&mut self) -> &mut CharacterData {
        self.blocks
            .iter_mut()
            .find_map(|b| match b {
                CharacterBlock::Character(c) => Some(c),
                _ => None,
            })
            .expect("parsed character files hold a CHAR block")
    }

    /// The character position block, if present.
    pub fn position(&self) -> Option<&CharacterPos> {
        self.blocks.iter().find_map(|b| match b {
            CharacterBlock::Position(p, _) => Some(p),
            _ => None,
        })
    }

    /// User extension, label and unknown blocks.
    pub fn other_blocks(&self) -> impl Iterator<Item = &RawBlock> {
        self.blocks.iter().filter_map(|b| match b {
            CharacterBlock::Other(r) => Some(r),
            _ => None,
        })
    }
}
