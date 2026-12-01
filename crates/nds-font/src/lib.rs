//! NITRO-System font resources (`NFTR`): typed parse, byte-exact write, glyph pixels,
//! character-code lookup, neutral exports (PNG glyph sheet, JSON metrics, BDF) and a
//! text renderer that follows the documented G2D character and string layout rules.
//!
//! # Sources
//! - `docs/G2D/NNS_G2DRuntime-BinaryFormat.pdf` (NITRO-System 2007-11-26), chapter 10
//!   "NFTR": block table (FINF and CGLP required and unique; CWDH, CMAP and UEXT
//!   optional), every structure layout, the three code-map methods and the linked lists.
//! - `include/nnsys/g2d/fmt/g2d_Font_data.h` revision 1.10 (resource version 1.1) for
//!   the structures and enums; the 2005-09-01 NNS_Library copy of the same header for
//!   the previous resource version 0.1 (`NNSG2dCharWidthsOld`, two-byte width entries,
//!   `reserved` byte in the info block) and for version 1.0, where the CGLP `flags`
//!   byte was `reserved`.
//! - `include/nnsys/g2d/g2d_Font.h` and the G2D function reference (`man/ja_JP/g2d/Font`,
//!   `CharCanvas`, `TextCanvas`): offsets resolve to the block body (the macro
//!   `NNS_G2D_FONT_MAX_GLYPH_INDEX` reads the block size at `pGlyph - 4`), the glyph
//!   count is `(CGLP size - header - 8) / cellSize`, a glyph image is
//!   `(cellWidth * cellHeight * bpp + 7) / 8` bytes, glyphs are left-aligned in the cell,
//!   `charWidth = left + glyphWidth + right`, a missing code uses `alterCharIndex`, a
//!   glyph without a width entry uses `defaultWidth`, and the flag bit layout
//!   (bit 0 vertical writing, bits 1-2 clockwise rotation in quarter turns).
//! - `docs/G2D/fontcvtr_Manual.pdf` 0.1.5: baseline sits between pixel rows, colour
//!   index 0 is transparent, the "Line Height" option is the line feed.
//!
//! Corpus-derived (our own retail sample run, not in the docs above):
//! - Pixels inside a glyph image are one continuous MSB-first bitstream (row-major, no
//!   row padding), which matches the documented cell size.
//! - Every block is padded with zero bytes to a 4-byte boundary; the padding is kept.
//! - Files with header version 1.2 (`0x0102`) carry a 24-byte info body: 4 bytes after
//!   `pMap` that are kept verbatim as [`FontInfo::extension`] (observed to repeat
//!   `cellHeight`, usually `maxCharWidth`, `baselinePos`, then 0).
//! - Some fonts carry an empty CGLP (cell 0x0, `cellSize` 0, no glyph images; metrics and
//!   code maps only), and one version 1.0 font stores 1 in the `reserved` byte that 1.1
//!   turned into flags. Both are accepted and written back verbatim.
//!
//! Runtime-derived (a game font loader in our own decompiles; not in the docs above):
//! - One converter family stores each glyph's three width bytes (`left`, `glyphWidth`,
//!   `charWidth`) at the start of its CGLP cell, so `cellSize` is 3 plus the image size.
//!   The loader reads `cellSize` bytes per glyph from `pGlyph + 8`, takes the widths from
//!   the first three bytes and decodes the image from the fourth
//!   ([`GlyphBlock::width_prefix`]).
//! - In those files the block under the `CWDH` signature is not an `NNSG2dFontWidth`:
//!   the loader copies `[pWidth, pMap)` as an opaque table of its own and never follows
//!   a `pNext`. It is kept raw as [`FontBlock::Other`].
//! - Their last code map spans every code (`0x0000`-`0xFFFF`) and its `pNext` addresses
//!   no block (it points just past the file). The loader's list walk stops at the first
//!   map whose range holds the code, so it never follows that link
//!   ([`CodeMap::dangling_next`]).
//! - The same files store a `fileSize` that does not cover all their blocks, and can
//!   store a block `size` without the block's alignment padding (the next block still
//!   starts on a 4-byte boundary). The loader never reads `fileSize`, `dataBlocks` or
//!   any block size: it reads the FINF body at a fixed offset and reaches the glyphs,
//!   the width table and the code maps through the FINF offsets, bounded by the
//!   archive's own size for the file. Such a file is read through [`LooseFraming`]: its
//!   blocks must run, padding included, exactly to the end of the buffer, and its cells
//!   must carry the width prefix.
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
}
#[allow(unused_imports)]
use prelude::*;

pub mod catalog;
mod encoding;
mod export;
mod pixels;
mod render;

pub use encoding::{code_to_char, cp1252_to_unicode, split_codes, str_to_codes, unicode_to_cp1252};
pub use export::{bdf, glyph_sheet, metrics_json, SheetOptions};
pub use render::{render_codes, render_text, Align, RenderOptions};

use formatkit_core::{Error, Result};
use nds_nitro::{NitroFile, Signature, BLOCK_HEADER_SIZE, FILE_HEADER_SIZE};

/// Header version of the previous resource format (`NNS_G2D_NFTR_PREV_VER`, 0.1).
pub const VERSION_0_1: u16 = 0x0001;
/// Resource version 1.0.
pub const VERSION_1_0: u16 = 0x0100;
/// Resource version 1.1 (`NNS_G2D_NFTR_VER`): adds rotation and vertical-writing flags.
pub const VERSION_1_1: u16 = 0x0101;
/// Resource version 1.2: seen in retail files only; adds 4 info bytes (see crate docs).
pub const VERSION_1_2: u16 = 0x0102;

/// Glyph index meaning "no glyph" (`NNS_G2D_GLYPH_INDEX_NOT_FOUND`).
pub const GLYPH_INDEX_NOT_FOUND: u16 = 0xFFFF;

/// Upper bound on blocks per file, checked before allocating.
pub const MAX_BLOCKS: usize = 0x4000;

const FILE_SIG: Signature = Signature(*b"RTFN");
const SIG_FINF: Signature = Signature(*b"FNIF");
const SIG_CGLP: Signature = Signature(*b"PLGC");
const SIG_CWDH: Signature = Signature(*b"HDWC");
const SIG_CMAP: Signature = Signature(*b"PAMC");

/// String encoding the font's code maps are keyed by (`NNSG2dFontEncoding`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Encoding {
    Utf8,
    Utf16,
    ShiftJis,
    Cp1252,
}

impl Encoding {
    pub fn from_raw(v: u8) -> Option<Self> {
        Some(match v {
            0 => Self::Utf8,
            1 => Self::Utf16,
            2 => Self::ShiftJis,
            3 => Self::Cp1252,
            _ => return None,
        })
    }

    pub fn to_raw(self) -> u8 {
        match self {
            Self::Utf8 => 0,
            Self::Utf16 => 1,
            Self::ShiftJis => 2,
            Self::Cp1252 => 3,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf16 => "UTF-16",
            Self::ShiftJis => "Shift_JIS",
            Self::Cp1252 => "CP1252",
        }
    }
}

/// The three width values of a glyph (`NNSG2dCharWidths`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct CharWidths {
    /// Left (leading) space; may be negative.
    pub left: i8,
    /// Width of the glyph image, left-aligned in the cell.
    pub glyph_width: u8,
    /// Advance: left + glyph width + right space. Version 0.1 files store only `left`
    /// and the glyph width; there this is `left + glyph_width` and is not written.
    pub char_width: i8,
}

impl CharWidths {
    /// Right (trailing) space, `charWidth - (left + glyphWidth)`.
    pub fn right(&self) -> i32 {
        self.char_width as i32 - (self.left as i32 + self.glyph_width as i32)
    }
}

/// Character-code mapping methods (`NNSG2dFontMappingMethod`) with their `mapInfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapMethod {
    /// `index = code - ccodeBegin + offset`.
    Direct { offset: u16 },
    /// `index = table[code - ccodeBegin]`; `0xFFFF` means no glyph.
    Table { indices: Vec<u16> },
    /// `(code, index)` pairs in ascending code order.
    Scan { entries: Vec<(u16, u16)> },
}

impl MapMethod {
    pub fn raw(&self) -> u16 {
        match self {
            Self::Direct { .. } => 0,
            Self::Table { .. } => 1,
            Self::Scan { .. } => 2,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Direct { .. } => "direct",
            Self::Table { .. } => "table",
            Self::Scan { .. } => "scan",
        }
    }
}

/// Font information block (`FINF`, `NNSG2dFontInformation`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontInfo {
    /// `NNSG2dFontType`; only 0 (glyph bitmap) is defined.
    pub font_type: u8,
    /// Line feed (line height) in pixels.
    pub linefeed: i8,
    /// Glyph used for codes the font does not contain.
    pub alter_char_index: u16,
    /// Widths for glyphs that no width block covers.
    pub default_width: CharWidths,
    /// Raw `NNSG2dFontEncoding` (validated to be a known value).
    pub encoding: u8,
    /// Version 0.1 only: the reserved byte after `encoding`.
    pub reserved_old: u8,
    /// Block index the `pGlyph` link points at.
    pub glyph_link: Option<usize>,
    /// Block index of the first width block (`pWidth`).
    pub width_link: Option<usize>,
    /// Block index of the first code map (`pMap`).
    pub map_link: Option<usize>,
    /// Bytes after `pMap` (version 1.2 files: 4 bytes), kept verbatim.
    pub extension: Vec<u8>,
}

impl FontInfo {
    pub fn encoding(&self) -> Encoding {
        Encoding::from_raw(self.encoding).unwrap_or(Encoding::Utf16)
    }
}

/// Font flag bit: font for vertical (top-to-bottom, right-to-left) writing.
pub const FLAG_TBRL: u8 = 1 << 0;
/// Font flag mask: glyph rotation, clockwise quarter turns in bits 1-2.
pub const FLAG_ROT_MASK: u8 = 3 << 1;

/// Glyph image block (`CGLP`, `NNSG2dFontGlyph`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlyphBlock {
    pub cell_width: u8,
    pub cell_height: u8,
    /// Bytes per glyph cell: the image, `(w * h * bpp + 7) / 8`, plus 3 when
    /// [`width_prefix`](Self::width_prefix) is set.
    pub cell_size: u16,
    /// Pixels from the cell top to the baseline.
    pub baseline_pos: i8,
    pub max_char_width: u8,
    /// Bits per pixel, 1 to 8.
    pub bpp: u8,
    /// `NNSG2dFontGlyphFlag`; in version 1.0 and older the byte is `reserved` (kept
    /// verbatim; one retail font stores 1 there).
    pub flags: u8,
    /// True for version 1.0 and older, where `flags` is the `reserved` byte: it is
    /// written back unchanged but carries no vertical-writing or rotation meaning.
    pub flags_reserved: bool,
    /// Each cell starts with the glyph's [`CharWidths`] (3 bytes) before its image (see
    /// the crate documentation). `false` for documented files.
    pub width_prefix: bool,
    /// All glyph cells, `cell_size` bytes each, glyph index order.
    pub data: Vec<u8>,
    /// Bytes after the last whole glyph (alignment padding).
    pub padding: Vec<u8>,
}

/// Bytes of the per-cell width prefix ([`GlyphBlock::width_prefix`]).
pub const CELL_WIDTH_PREFIX: usize = 3;

impl GlyphBlock {
    pub fn glyph_count(&self) -> usize {
        self.data.len() / self.cell_size.max(1) as usize
    }

    fn prefix_len(&self) -> usize {
        if self.width_prefix {
            CELL_WIDTH_PREFIX
        } else {
            0
        }
    }

    fn cell(&self, index: usize) -> Option<&[u8]> {
        let cs = self.cell_size as usize;
        let start = index.checked_mul(cs)?;
        self.data.get(start..start.checked_add(cs)?)
    }

    /// The stored image bytes of one glyph (after the width prefix, if any).
    pub fn glyph_bytes(&self, index: usize) -> Option<&[u8]> {
        self.cell(index)?.get(self.prefix_len()..)
    }

    /// The widths a [`width_prefix`](Self::width_prefix) cell stores; `None` for
    /// documented cells or an index past the glyph count.
    pub fn cell_widths(&self, index: usize) -> Option<CharWidths> {
        if !self.width_prefix {
            return None;
        }
        let c = self.cell(index)?;
        Some(CharWidths {
            left: c[0] as i8,
            glyph_width: c[1],
            char_width: c[2] as i8,
        })
    }

    /// One glyph as `cell_width * cell_height` pixel values (`0..2^bpp`), row-major.
    pub fn glyph_pixels(&self, index: usize) -> Option<Vec<u8>> {
        let bytes = self.glyph_bytes(index)?;
        pixels::unpack(
            bytes,
            self.cell_width as usize * self.cell_height as usize,
            self.bpp,
        )
    }

    /// Replace one glyph from pixel values; values above `2^bpp - 1` are rejected.
    pub fn set_glyph_pixels(&mut self, index: usize, values: &[u8]) -> Result<()> {
        let n = self.cell_width as usize * self.cell_height as usize;
        if values.len() != n {
            return Err(Error::InvalidField {
                what: "glyph pixel count",
                value: values.len() as u64,
            });
        }
        let pre = self.prefix_len();
        let cs = self.cell_size as usize;
        let img = cs.saturating_sub(pre);
        let packed = pixels::pack(values, self.bpp, img)?;
        let bad = || Error::InvalidField {
            what: "glyph index",
            value: index as u64,
        };
        let start = index
            .checked_mul(cs)
            .and_then(|s| s.checked_add(pre))
            .ok_or_else(bad)?;
        let end = start.checked_add(img).ok_or_else(bad)?;
        let dst = self.data.get_mut(start..end).ok_or_else(bad)?;
        dst.copy_from_slice(&packed);
        Ok(())
    }

    /// Vertical-writing flag (version 1.1 and later).
    pub fn is_vertical(&self) -> bool {
        !self.flags_reserved && self.flags & FLAG_TBRL != 0
    }

    /// Clockwise rotation of the stored glyphs in degrees (0, 90, 180, 270).
    pub fn rotation_degrees(&self) -> u16 {
        if self.flags_reserved {
            return 0;
        }
        ((self.flags & FLAG_ROT_MASK) >> 1) as u16 * 90
    }
}

/// Character width block (`CWDH`, `NNSG2dFontWidth`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidthBlock {
    pub index_begin: u16,
    pub index_end: u16,
    /// Block index of the next width block (`pNext`).
    pub next: Option<usize>,
    /// `index_end - index_begin + 1` entries.
    pub widths: Vec<CharWidths>,
    pub padding: Vec<u8>,
}

/// Character code map block (`CMAP`, `NNSG2dFontCodeMap`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeMap {
    pub ccode_begin: u16,
    pub ccode_end: u16,
    pub reserved: u16,
    /// Block index of the next code map (`pNext`).
    pub next: Option<usize>,
    /// Runtime-variant files only: a stored `pNext` that addresses no block, kept
    /// verbatim. Accepted only on a map spanning every code (`0x0000`-`0xFFFF`), which
    /// ends the runtime's list walk before the link is followed. `next` is then `None`.
    pub dangling_next: Option<u32>,
    pub method: MapMethod,
    pub padding: Vec<u8>,
}

impl CodeMap {
    /// The glyph index this map gives `code`, if it converts it.
    pub fn lookup(&self, code: u16) -> Option<u16> {
        if code < self.ccode_begin || code > self.ccode_end {
            return None;
        }
        let rel = (code - self.ccode_begin) as usize;
        let idx = match &self.method {
            MapMethod::Direct { offset } => (rel as u32 + *offset as u32).min(0xFFFF) as u16,
            MapMethod::Table { indices } => *indices.get(rel)?,
            MapMethod::Scan { entries } => {
                let i = entries.binary_search_by_key(&code, |e| e.0).ok()?;
                entries[i].1
            }
        };
        (idx != GLYPH_INDEX_NOT_FOUND).then_some(idx)
    }

    /// Every `(code, glyph index)` pair this map defines.
    pub fn pairs(&self) -> Vec<(u16, u16)> {
        match &self.method {
            MapMethod::Direct { offset } => (self.ccode_begin..=self.ccode_end)
                .map(|c| (c, (c - self.ccode_begin).wrapping_add(*offset)))
                .collect(),
            MapMethod::Table { indices } => indices
                .iter()
                .enumerate()
                .filter(|(_, &i)| i != GLYPH_INDEX_NOT_FOUND)
                .map(|(k, &i)| (self.ccode_begin.wrapping_add(k as u16), i))
                .collect(),
            MapMethod::Scan { entries } => entries.clone(),
        }
    }
}

/// One data block, in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontBlock {
    Info(FontInfo),
    Glyphs(GlyphBlock),
    Widths(WidthBlock),
    Map(CodeMap),
    /// Any other block (for example the common `UEXT` user extension), kept raw.
    Other {
        kind: [u8; 4],
        payload: Vec<u8>,
    },
}

impl FontBlock {
    fn signature(&self) -> [u8; 4] {
        match self {
            Self::Info(_) => SIG_FINF.0,
            Self::Glyphs(_) => SIG_CGLP.0,
            Self::Widths(_) => SIG_CWDH.0,
            Self::Map(_) => SIG_CMAP.0,
            Self::Other { kind, .. } => *kind,
        }
    }
}

/// A parsed NFTR file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Font {
    /// File header version (see the `VERSION_*` constants).
    pub version: u16,
    /// Bytes between the 16-byte file header and `headerSize`.
    pub header_extension: Vec<u8>,
    /// All data blocks in file order. Exactly one `Info` and one `Glyphs`.
    pub blocks: Vec<FontBlock>,
    /// Bytes after the last block inside `fileSize`.
    pub slack: Vec<u8>,
    /// Bytes after `fileSize` in the parsed buffer.
    pub trailing: Vec<u8>,
    /// The stored framing when it departs from the documented one ([`LooseFraming`]);
    /// `None` for documented files.
    pub loose: Option<LooseFraming>,
}

/// Header fields of a file whose framing the documented rules reject but the runtime
/// reads (see the crate documentation). The parsed [`Font`] describes the file as if
/// `fileSize` covered every block and every block `size` included its padding; these
/// are the values actually stored, so the file writes back unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LooseFraming {
    /// `fileSize` as stored.
    pub declared_file_size: u32,
    /// Per block, in file order: alignment padding bytes the stored `size` leaves out
    /// (0-3).
    pub size_shortfall: Vec<u8>,
}

/// The documented framing of a loose file: `fileSize` set to the buffer length and each
/// block `size` widened to its 4-byte-aligned extent. `None` unless every one of the
/// `dataBlocks` blocks is in bounds, any widening covers zero bytes only, the blocks end
/// exactly at the buffer end, and something actually differs from the stored header.
fn normalize_loose(data: &[u8]) -> Option<(Vec<u8>, LooseFraming)> {
    if data.len() < FILE_HEADER_SIZE || data.len() > u32::MAX as usize || data[..4] != FILE_SIG.0 {
        return None;
    }
    let declared = rd_u32(data, 8);
    let header_size = rd_u16(data, 12) as usize;
    let count = rd_u16(data, 14) as usize;
    if header_size < FILE_HEADER_SIZE || count == 0 || count > MAX_BLOCKS {
        return None;
    }
    let mut out = data.to_vec();
    let mut shortfall = Vec::with_capacity(count);
    let mut off = header_size;
    for _ in 0..count {
        if off.checked_add(BLOCK_HEADER_SIZE)? > data.len() {
            return None;
        }
        let size = rd_u32(data, off + 4) as usize;
        if size < BLOCK_HEADER_SIZE {
            return None;
        }
        let end = off.checked_add(size)?;
        let aligned = end.checked_add(3)? & !3;
        if aligned > data.len() || data[end..aligned].iter().any(|&b| b != 0) {
            return None;
        }
        let pad = aligned - end;
        if pad != 0 {
            out[off + 4..off + 8].copy_from_slice(&((size + pad) as u32).to_le_bytes());
        }
        shortfall.push(pad as u8);
        off = aligned;
    }
    if off != data.len() || (declared as usize == off && shortfall.iter().all(|&p| p == 0)) {
        return None;
    }
    out[8..12].copy_from_slice(&(off as u32).to_le_bytes());
    Some((
        out,
        LooseFraming {
            declared_file_size: declared,
            size_shortfall: shortfall,
        },
    ))
}

fn rd_u16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn rd_u32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn need(payload: &[u8], n: usize, offset: usize) -> Result<()> {
    if payload.len() < n {
        Err(Error::Truncated {
            offset,
            needed: n,
            available: payload.len(),
        })
    } else {
        Ok(())
    }
}

fn check_padding(pad: &[u8], what: &'static str) -> Result<()> {
    if pad.len() >= 4 {
        return Err(Error::Trailing(pad.len()));
    }
    if pad.iter().any(|&b| b != 0) {
        return Err(Error::InvalidField {
            what,
            value: pad.iter().fold(0u64, |a, &b| (a << 8) | b as u64),
        });
    }
    Ok(())
}

fn nitro_err(e: nds_nitro::NitroError) -> Error {
    match e {
        nds_nitro::NitroError::Truncated { need, have, .. } => Error::Truncated {
            offset: 0,
            needed: need,
            available: have,
        },
        other => Error::Malformed(other.to_string()),
    }
}

fn is_old(version: u16) -> bool {
    version < VERSION_1_0
}

fn parse_info(p: &[u8], at: usize, version: u16) -> Result<(FontInfo, [u32; 3])> {
    need(p, 20, at)?;
    let font_type = p[0];
    if font_type != 0 {
        return Err(Error::InvalidField {
            what: "FINF fontType",
            value: font_type as u64,
        });
    }
    let left = p[4] as i8;
    let (default_width, encoding, reserved_old) = if is_old(version) {
        let w = CharWidths {
            left,
            glyph_width: p[5],
            char_width: left.wrapping_add(p[5] as i8),
        };
        (w, p[6], p[7])
    } else {
        let w = CharWidths {
            left,
            glyph_width: p[5],
            char_width: p[6] as i8,
        };
        (w, p[7], 0)
    };
    if Encoding::from_raw(encoding).is_none() {
        return Err(Error::InvalidField {
            what: "FINF encoding",
            value: encoding as u64,
        });
    }
    let extension = p[20..].to_vec();
    let ext_ok = match version {
        VERSION_1_2 => extension.len() == 4,
        _ => extension.is_empty(),
    };
    if !ext_ok {
        return Err(Error::InvalidField {
            what: "FINF size for version",
            value: p.len() as u64,
        });
    }
    let info = FontInfo {
        font_type,
        linefeed: p[1] as i8,
        alter_char_index: rd_u16(p, 2),
        default_width,
        encoding,
        reserved_old,
        glyph_link: None,
        width_link: None,
        map_link: None,
        extension,
    };
    Ok((info, [rd_u32(p, 8), rd_u32(p, 12), rd_u32(p, 16)]))
}

fn parse_glyphs(p: &[u8], at: usize, version: u16, width_prefix: bool) -> Result<GlyphBlock> {
    need(p, 8, at)?;
    let (cw, ch, cs, bpp) = (p[0], p[1], rd_u16(p, 2), p[6]);
    if !(1..=8).contains(&bpp) {
        return Err(Error::InvalidField {
            what: "CGLP bpp",
            value: bpp as u64,
        });
    }
    let image = (cw as usize * ch as usize * bpp as usize).div_ceil(8);
    let expect = if width_prefix {
        image + CELL_WIDTH_PREFIX
    } else {
        image
    };
    if cs as usize != expect {
        return Err(Error::InvalidField {
            what: "CGLP cellSize",
            value: cs as u64,
        });
    }
    // Retail fonts with an empty 0x0 cell (cellSize 0) carry no glyph images: metrics
    // and code maps only. The whole body is then padding and must be zero.
    let body = &p[8..];
    let whole = match cs {
        0 => 0,
        _ => body.len() / cs as usize * cs as usize,
    };
    let padding = body[whole..].to_vec();
    check_padding(&padding, "CGLP padding")?;
    Ok(GlyphBlock {
        cell_width: cw,
        cell_height: ch,
        cell_size: cs,
        baseline_pos: p[4] as i8,
        max_char_width: p[5],
        bpp,
        flags: p[7],
        flags_reserved: version <= VERSION_1_0,
        width_prefix,
        data: body[..whole].to_vec(),
        padding,
    })
}

fn parse_widths(p: &[u8], at: usize, version: u16) -> Result<(WidthBlock, u32)> {
    need(p, 8, at)?;
    let (ib, ie) = (rd_u16(p, 0), rd_u16(p, 2));
    if ie < ib {
        return Err(Error::InvalidField {
            what: "CWDH indexEnd",
            value: ie as u64,
        });
    }
    let n = (ie - ib) as usize + 1;
    let old = is_old(version);
    let es = if old { 2 } else { 3 };
    let used = 8 + n * es;
    need(p, used, at)?;
    let widths = p[8..used]
        .chunks_exact(es)
        .map(|e| CharWidths {
            left: e[0] as i8,
            glyph_width: e[1],
            char_width: if old {
                (e[0] as i8).wrapping_add(e[1] as i8)
            } else {
                e[2] as i8
            },
        })
        .collect();
    let padding = p[used..].to_vec();
    check_padding(&padding, "CWDH padding")?;
    let block = WidthBlock {
        index_begin: ib,
        index_end: ie,
        next: None,
        widths,
        padding,
    };
    Ok((block, rd_u32(p, 4)))
}

fn parse_map(p: &[u8], at: usize) -> Result<(CodeMap, u32)> {
    need(p, 12, at)?;
    let (cb, ce, m, r) = (rd_u16(p, 0), rd_u16(p, 2), rd_u16(p, 4), rd_u16(p, 6));
    if ce < cb {
        return Err(Error::InvalidField {
            what: "CMAP ccodeEnd",
            value: ce as u64,
        });
    }
    let info = &p[12..];
    let (method, used) = match m {
        0 => {
            need(info, 2, at + 12)?;
            let offset = rd_u16(info, 0);
            (MapMethod::Direct { offset }, 2)
        }
        1 => {
            let n = (ce - cb) as usize + 1;
            need(info, n * 2, at + 12)?;
            let indices = (0..n).map(|i| rd_u16(info, i * 2)).collect();
            (MapMethod::Table { indices }, n * 2)
        }
        2 => {
            need(info, 2, at + 12)?;
            let n = rd_u16(info, 0) as usize;
            need(info, 2 + n * 4, at + 12)?;
            let entries = (0..n)
                .map(|i| (rd_u16(info, 2 + i * 4), rd_u16(info, 4 + i * 4)))
                .collect();
            (MapMethod::Scan { entries }, 2 + n * 4)
        }
        _ => {
            return Err(Error::InvalidField {
                what: "CMAP mappingMethod",
                value: m as u64,
            })
        }
    };
    let padding = info[used..].to_vec();
    check_padding(&padding, "CMAP padding")?;
    let map = CodeMap {
        ccode_begin: cb,
        ccode_end: ce,
        reserved: r,
        next: None,
        dangling_next: None,
        method,
        padding,
    };
    Ok((map, rd_u32(p, 8)))
}

impl Font {
    /// Parse and strictly validate an NFTR file. A file the documented rules reject is
    /// read as the runtime variant described in the crate documentation when it
    /// qualifies: loose framing ([`LooseFraming`]) together with width-prefixed cells.
    pub fn parse(data: &[u8]) -> Result<Self> {
        match Self::parse_layout(data, false) {
            Err(e) => match normalize_loose(data) {
                Some((normal, loose)) => {
                    let mut font = Self::parse_layout(&normal, true).map_err(|_| e)?;
                    font.loose = Some(loose);
                    Ok(font)
                }
                None => Err(e),
            },
            ok => ok,
        }
    }

    fn parse_layout(data: &[u8], width_prefix: bool) -> Result<Self> {
        let file = NitroFile::parse(data).map_err(nitro_err)?;
        if file.header.signature != FILE_SIG {
            return Err(Error::BadMagic {
                offset: 0,
                expected: u32::from_le_bytes(FILE_SIG.0),
                found: u32::from_le_bytes(file.header.signature.0),
            });
        }
        let version = file.header.version;
        if !matches!(
            version,
            VERSION_0_1 | VERSION_1_0 | VERSION_1_1 | VERSION_1_2
        ) {
            return Err(Error::Unsupported(format!("NFTR version {version:#06x}")));
        }
        if file.blocks.len() > MAX_BLOCKS {
            return Err(Error::ResourceLimit {
                resource: "NFTR blocks",
                requested: file.blocks.len() as u64,
                limit: MAX_BLOCKS as u64,
            });
        }
        // Offset pointers address the block body, 8 bytes past the block header.
        let resolve = |ptr: u32, want: Signature, what: &'static str| -> Result<Option<usize>> {
            if ptr == 0 {
                return Ok(None);
            }
            file.blocks
                .iter()
                .position(|b| b.offset + BLOCK_HEADER_SIZE == ptr as usize && b.kind == want)
                .map(Some)
                .ok_or(Error::InvalidField {
                    what,
                    value: ptr as u64,
                })
        };
        let mut blocks = Vec::with_capacity(file.blocks.len());
        let (mut n_info, mut n_glyph) = (0, 0);
        for blk in &file.blocks {
            let p = blk.payload;
            let at = blk.offset + BLOCK_HEADER_SIZE;
            blocks.push(match blk.kind {
                k if k == SIG_FINF => {
                    n_info += 1;
                    let (mut info, [g, w, m]) = parse_info(p, at, version)?;
                    info.glyph_link = resolve(g, SIG_CGLP, "FINF pGlyph")?;
                    info.width_link = resolve(w, SIG_CWDH, "FINF pWidth")?;
                    info.map_link = resolve(m, SIG_CMAP, "FINF pMap")?;
                    FontBlock::Info(info)
                }
                k if k == SIG_CGLP => {
                    n_glyph += 1;
                    FontBlock::Glyphs(parse_glyphs(p, at, version, width_prefix)?)
                }
                k if k == SIG_CWDH && !width_prefix => {
                    let (mut w, next) = parse_widths(p, at, version)?;
                    w.next = resolve(next, SIG_CWDH, "CWDH pNext")?;
                    FontBlock::Widths(w)
                }
                k if k == SIG_CMAP => {
                    let (mut m, next) = parse_map(p, at)?;
                    m.next = match resolve(next, SIG_CMAP, "CMAP pNext") {
                        Err(_) if width_prefix && m.ccode_begin == 0 && m.ccode_end == 0xFFFF => {
                            m.dangling_next = Some(next);
                            None
                        }
                        r => r?,
                    };
                    FontBlock::Map(m)
                }
                other => FontBlock::Other {
                    kind: other.0,
                    payload: p.to_vec(),
                },
            });
        }
        if n_info != 1 {
            return Err(Error::InvalidField {
                what: "FINF block count",
                value: n_info as u64,
            });
        }
        if n_glyph != 1 {
            return Err(Error::InvalidField {
                what: "CGLP block count",
                value: n_glyph as u64,
            });
        }
        let font = Font {
            version,
            header_extension: file.header_extension().to_vec(),
            blocks,
            slack: file.slack().to_vec(),
            trailing: file.trailing.to_vec(),
            loose: None,
        };
        if font.info().glyph_link.is_none() {
            return Err(Error::InvalidField {
                what: "FINF pGlyph",
                value: 0,
            });
        }
        font.width_chain()?;
        font.map_chain()?;
        Ok(font)
    }

    fn chain(
        &self,
        start: Option<usize>,
        next: impl Fn(&FontBlock) -> Option<Option<usize>>,
    ) -> Result<Vec<usize>> {
        let mut out = Vec::new();
        let mut cur = start;
        while let Some(i) = cur {
            if out.len() >= self.blocks.len() {
                return Err(Error::Malformed("linked block list has a cycle".into()));
            }
            out.push(i);
            cur = self.blocks.get(i).and_then(&next).flatten();
        }
        Ok(out)
    }

    fn width_chain(&self) -> Result<Vec<usize>> {
        self.chain(self.info().width_link, |b| match b {
            FontBlock::Widths(w) => Some(w.next),
            _ => None,
        })
    }

    fn map_chain(&self) -> Result<Vec<usize>> {
        self.chain(self.info().map_link, |b| match b {
            FontBlock::Map(m) => Some(m.next),
            _ => None,
        })
    }

    /// Serialize; byte-identical to the parsed input for every valid file.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let old = is_old(self.version);
        let header_size = FILE_HEADER_SIZE + self.header_extension.len();
        // Payload sizes do not depend on link values, so lay out first, then link.
        let mut bodies = Vec::with_capacity(self.blocks.len());
        let mut off = header_size;
        for b in &self.blocks {
            bodies.push(off + BLOCK_HEADER_SIZE);
            off += BLOCK_HEADER_SIZE + self.payload(b, None, old)?.len();
        }
        let file_size = off + self.slack.len();
        let file_size_u32 = u32::try_from(file_size).map_err(|_| Error::ResourceLimit {
            resource: "NFTR file size",
            requested: file_size as u64,
            limit: u32::MAX as u64,
        })?;
        let mut out = Vec::with_capacity(file_size + self.trailing.len());
        out.extend_from_slice(&FILE_SIG.0);
        out.extend_from_slice(&nds_nitro::BYTE_ORDER_LITTLE.to_le_bytes());
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&file_size_u32.to_le_bytes());
        out.extend_from_slice(&(header_size as u16).to_le_bytes());
        out.extend_from_slice(&(self.blocks.len() as u16).to_le_bytes());
        out.extend_from_slice(&self.header_extension);
        for b in &self.blocks {
            let p = self.payload(b, Some(&bodies), old)?;
            out.extend_from_slice(&b.signature());
            out.extend_from_slice(&((BLOCK_HEADER_SIZE + p.len()) as u32).to_le_bytes());
            out.extend_from_slice(&p);
        }
        out.extend_from_slice(&self.slack);
        out.extend_from_slice(&self.trailing);
        if let Some(l) = &self.loose {
            if l.size_shortfall.len() != self.blocks.len() {
                return Err(Error::InvalidField {
                    what: "loose framing block count",
                    value: l.size_shortfall.len() as u64,
                });
            }
            out[8..12].copy_from_slice(&l.declared_file_size.to_le_bytes());
            let mut off = header_size;
            for &pad in &l.size_shortfall {
                let size = rd_u32(&out, off + 4) as usize;
                if pad > 3 || size < BLOCK_HEADER_SIZE + pad as usize {
                    return Err(Error::InvalidField {
                        what: "loose framing size shortfall",
                        value: pad as u64,
                    });
                }
                out[off + 4..off + 8]
                    .copy_from_slice(&((size - pad as usize) as u32).to_le_bytes());
                off += size;
            }
        }
        Ok(out)
    }

    fn payload(&self, b: &FontBlock, bodies: Option<&[usize]>, old: bool) -> Result<Vec<u8>> {
        let link = |l: Option<usize>| -> Result<[u8; 4]> {
            let v = match (l, bodies) {
                (None, _) | (_, None) => 0,
                (Some(i), Some(bodies)) => *bodies.get(i).ok_or(Error::InvalidField {
                    what: "block link",
                    value: i as u64,
                })? as u32,
            };
            Ok(v.to_le_bytes())
        };
        let mut p = Vec::new();
        match b {
            FontBlock::Info(f) => {
                p.extend_from_slice(&[f.font_type, f.linefeed as u8]);
                p.extend_from_slice(&f.alter_char_index.to_le_bytes());
                p.extend_from_slice(&[f.default_width.left as u8, f.default_width.glyph_width]);
                if old {
                    p.extend_from_slice(&[f.encoding, f.reserved_old]);
                } else {
                    p.extend_from_slice(&[f.default_width.char_width as u8, f.encoding]);
                }
                p.extend_from_slice(&link(f.glyph_link)?);
                p.extend_from_slice(&link(f.width_link)?);
                p.extend_from_slice(&link(f.map_link)?);
                p.extend_from_slice(&f.extension);
            }
            FontBlock::Glyphs(g) => {
                p.extend_from_slice(&[g.cell_width, g.cell_height]);
                p.extend_from_slice(&g.cell_size.to_le_bytes());
                p.extend_from_slice(&[g.baseline_pos as u8, g.max_char_width, g.bpp, g.flags]);
                p.extend_from_slice(&g.data);
                p.extend_from_slice(&g.padding);
            }
            FontBlock::Widths(w) => {
                p.extend_from_slice(&w.index_begin.to_le_bytes());
                p.extend_from_slice(&w.index_end.to_le_bytes());
                p.extend_from_slice(&link(w.next)?);
                for e in &w.widths {
                    p.extend_from_slice(&[e.left as u8, e.glyph_width]);
                    if !old {
                        p.push(e.char_width as u8);
                    }
                }
                p.extend_from_slice(&w.padding);
            }
            FontBlock::Map(m) => {
                p.extend_from_slice(&m.ccode_begin.to_le_bytes());
                p.extend_from_slice(&m.ccode_end.to_le_bytes());
                p.extend_from_slice(&m.method.raw().to_le_bytes());
                p.extend_from_slice(&m.reserved.to_le_bytes());
                match (m.next, m.dangling_next) {
                    (None, Some(raw)) => p.extend_from_slice(&raw.to_le_bytes()),
                    _ => p.extend_from_slice(&link(m.next)?),
                }
                match &m.method {
                    MapMethod::Direct { offset } => p.extend_from_slice(&offset.to_le_bytes()),
                    MapMethod::Table { indices } => {
                        for i in indices {
                            p.extend_from_slice(&i.to_le_bytes());
                        }
                    }
                    MapMethod::Scan { entries } => {
                        p.extend_from_slice(&(entries.len() as u16).to_le_bytes());
                        for (c, i) in entries {
                            p.extend_from_slice(&c.to_le_bytes());
                            p.extend_from_slice(&i.to_le_bytes());
                        }
                    }
                }
                p.extend_from_slice(&m.padding);
            }
            FontBlock::Other { payload, .. } => p.extend_from_slice(payload),
        }
        Ok(p)
    }

    /// The font information block.
    pub fn info(&self) -> &FontInfo {
        self.blocks
            .iter()
            .find_map(|b| match b {
                FontBlock::Info(i) => Some(i),
                _ => None,
            })
            .expect("validated: exactly one FINF")
    }

    /// The glyph block.
    pub fn glyphs(&self) -> &GlyphBlock {
        self.blocks
            .iter()
            .find_map(|b| match b {
                FontBlock::Glyphs(g) => Some(g),
                _ => None,
            })
            .expect("validated: exactly one CGLP")
    }

    /// Mutable glyph block, for editing glyph images.
    pub fn glyphs_mut(&mut self) -> &mut GlyphBlock {
        self.blocks
            .iter_mut()
            .find_map(|b| match b {
                FontBlock::Glyphs(g) => Some(g),
                _ => None,
            })
            .expect("validated: exactly one CGLP")
    }

    pub fn encoding(&self) -> Encoding {
        self.info().encoding()
    }

    /// Width blocks in linked-list order from `pWidth`.
    pub fn width_blocks(&self) -> Vec<&WidthBlock> {
        let idx = self.width_chain().unwrap_or_default();
        idx.iter()
            .filter_map(|&i| match &self.blocks[i] {
                FontBlock::Widths(w) => Some(w),
                _ => None,
            })
            .collect()
    }

    /// Code maps in linked-list order from `pMap`.
    pub fn code_maps(&self) -> Vec<&CodeMap> {
        let idx = self.map_chain().unwrap_or_default();
        idx.iter()
            .filter_map(|&i| match &self.blocks[i] {
                FontBlock::Map(m) => Some(m),
                _ => None,
            })
            .collect()
    }

    /// Glyph index for a code, or `None` (`NNS_G2dFontFindGlyphIndex`): the first map in
    /// list order that converts the code wins.
    pub fn find_glyph_index(&self, code: u16) -> Option<u16> {
        self.code_maps().iter().find_map(|m| m.lookup(code))
    }

    /// Glyph index for a code, falling back to the alternate glyph
    /// (`NNS_G2dFontGetGlyphIndex`).
    pub fn glyph_index(&self, code: u16) -> u16 {
        self.find_glyph_index(code)
            .unwrap_or(self.info().alter_char_index)
    }

    /// Widths of a glyph: the first width block covering it, else the default.
    pub fn widths_of(&self, index: u16) -> CharWidths {
        self.own_widths(index).unwrap_or(self.info().default_width)
    }

    /// The glyph's own width entry: its cell's widths for width-prefixed cells, else the
    /// first width block covering it.
    pub fn own_widths(&self, index: u16) -> Option<CharWidths> {
        let g = self.glyphs();
        if g.width_prefix {
            return g.cell_widths(index as usize);
        }
        self.width_blocks().iter().find_map(|w| {
            (index >= w.index_begin && index <= w.index_end)
                .then(|| w.widths.get((index - w.index_begin) as usize).copied())
                .flatten()
        })
    }

    /// Font code for one character in this font's encoding, or `None` when the encoding
    /// cannot express it (outside CP1252, outside the 16-bit range, not in CP932).
    pub fn code_for_char(&self, c: char) -> Option<u16> {
        match self.encoding() {
            Encoding::Utf8 | Encoding::Utf16 => u16::try_from(c as u32).ok(),
            Encoding::Cp1252 => unicode_to_cp1252(c).map(u16::from),
            Encoding::ShiftJis => {
                let (b, n) = formatkit_core::text::encode_cp932_char(c)?;
                Some(if n == 1 {
                    u16::from(b[0])
                } else {
                    u16::from(b[0]) << 8 | u16::from(b[1])
                })
            }
        }
    }

    /// Characters of `text` this font cannot draw: the code map has no entry for them
    /// (the runtime would substitute `alterCharIndex`), or the font's encoding cannot
    /// express them at all. Control characters (line feeds, tabs) are layout, not glyphs,
    /// and are skipped. Each missing character is reported once, in first-use order.
    pub fn missing_chars(&self, text: &str) -> Vec<char> {
        let mut out: Vec<char> = Vec::new();
        for c in text.chars() {
            if c.is_control() || out.contains(&c) {
                continue;
            }
            if self
                .code_for_char(c)
                .and_then(|k| self.find_glyph_index(k))
                .is_none()
            {
                out.push(c);
            }
        }
        out
    }

    /// Every mapped `(code, glyph index)` pair, resolved as the runtime would (earlier
    /// maps shadow later ones), sorted by code.
    pub fn mapping(&self) -> Vec<(u16, u16)> {
        let mut seen = alloc::collections::BTreeMap::new();
        for m in self.code_maps() {
            for (c, i) in m.pairs() {
                seen.entry(c).or_insert(i);
            }
        }
        seen.into_iter().collect()
    }

    /// Cross-reference findings that do not break the structure: glyph indices or width
    /// ranges past the glyph count, an out-of-range alternate glyph, unsorted scan maps,
    /// list blocks not reachable from the info block.
    pub fn lint(&self) -> Vec<String> {
        let mut out = Vec::new();
        let n = self.glyphs().glyph_count();
        let info = self.info();
        if info.alter_char_index as usize >= n {
            out.push(format!(
                "alterCharIndex {} >= glyph count {n}",
                info.alter_char_index
            ));
        }
        for (k, w) in self.width_blocks().iter().enumerate() {
            if w.index_end as usize >= n {
                out.push(format!(
                    "width block {k} ends at {} >= glyph count {n}",
                    w.index_end
                ));
            }
        }
        for (k, m) in self.code_maps().iter().enumerate() {
            if let MapMethod::Scan { entries } = &m.method {
                if entries.windows(2).any(|w| w[0].0 >= w[1].0) {
                    out.push(format!("scan map {k} is not strictly sorted"));
                }
            }
            let bad = m.pairs().iter().filter(|p| p.1 as usize >= n).count();
            if bad > 0 {
                out.push(format!(
                    "map {k} ({}) has {bad} glyph indices >= {n}",
                    m.method.name()
                ));
            }
        }
        let listed = self.width_blocks().len() + self.code_maps().len();
        let present = self
            .blocks
            .iter()
            .filter(|b| matches!(b, FontBlock::Widths(_) | FontBlock::Map(_)))
            .count();
        if listed != present {
            out.push(format!(
                "{} width/map blocks are not linked from FINF",
                present.saturating_sub(listed)
            ));
        }
        out
    }
}
