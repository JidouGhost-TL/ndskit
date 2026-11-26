//! The data blocks of NITRO-CHARACTER data files, one type per block layout.
//!
//! Layouts are the element tables of NITRO-CHARACTER Data File Format Specifications
//! 1.0.6 (2005-09-13) / 1.0.7 (2006-06-26); the table numbers are given on each type.
//! Every type keeps the bytes the tables call padding, so writes are exact.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::framing::{field, Put, Rd};
use nds_g2d::Result;

/// `BitMode` of `CHAR` and `SCRN` (Tables 4-2, 6-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BitMode {
    /// 0: 4-bit mode, 16 colors × 16 palettes.
    Color16x16,
    /// 1: 8-bit mode, 256 colors × 1 palette.
    Color256x1,
    /// 2: extended 8-bit mode, 256 colors × 16 palettes.
    Color256x16,
}

impl BitMode {
    pub fn from_u32(v: u32) -> Option<Self> {
        match v {
            0 => Some(Self::Color16x16),
            1 => Some(Self::Color256x1),
            2 => Some(Self::Color256x16),
            _ => None,
        }
    }

    pub fn to_u32(self) -> u32 {
        match self {
            Self::Color16x16 => 0,
            Self::Color256x1 => 1,
            Self::Color256x16 => 2,
        }
    }

    /// Bytes in one 8×8 character: 32 at 4 bits per pixel, 64 at 8.
    pub fn char_bytes(self) -> usize {
        match self {
            Self::Color16x16 => 32,
            _ => 64,
        }
    }

    pub fn bpp(self) -> nds_g2d::Bpp {
        match self {
            Self::Color16x16 => nds_g2d::Bpp::Four,
            _ => nds_g2d::Bpp::Eight,
        }
    }

    /// Colors per palette.
    pub fn palette_colors(self) -> usize {
        match self {
            Self::Color16x16 => 16,
            _ => 256,
        }
    }
}

fn pad4(n: usize) -> usize {
    (4 - n % 4) % 4
}

/// Zero padding that rounds `used` up to a multiple of 4, as the tables require. Taken
/// from the rest of the payload, which must be exactly that long.
fn padding(r: &mut Rd<'_>, used: usize, what: &'static str) -> Result<Vec<u8>> {
    let rest = r.rest();
    if rest.len() != pad4(used) {
        return Err(field(what, rest.len() as u64));
    }
    Ok(rest.to_vec())
}

/// Table 4-2: the `CHAR` block of an ncg file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharBlock {
    /// `CharWidth`, in characters.
    pub width: u32,
    /// `CharHeight`, in characters.
    pub height: u32,
    pub bit_mode: BitMode,
    /// `CharData`: `width * height` characters in 2D (row-major character) order.
    pub data: Vec<u8>,
}

impl CharBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "CHAR");
        let width = r.u32()?;
        let height = r.u32()?;
        let raw = r.u32()?;
        let bit_mode = BitMode::from_u32(raw).ok_or(field("CHAR BitMode", raw as u64))?;
        let n = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(bit_mode.char_bytes()))
            .ok_or(field("CHAR size", width as u64))?;
        if r.left() != n {
            return Err(field("CHAR CharData size", r.left() as u64));
        }
        Ok(Self {
            width,
            height,
            bit_mode,
            data: r.rest().to_vec(),
        })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(12 + self.data.len());
        o.put32(self.width);
        o.put32(self.height);
        o.put32(self.bit_mode.to_u32());
        o.extend_from_slice(&self.data);
        o
    }

    /// Number of characters.
    pub fn char_count(&self) -> usize {
        self.data.len() / self.bit_mode.char_bytes()
    }

    /// The character data as an [`nds_g2d::CharacterData`] (2D mapping).
    pub fn to_character_data(&self) -> nds_g2d::CharacterData {
        nds_g2d::CharacterData::new_2d(
            self.width.min(0xFFFE) as u16,
            self.height.min(0xFFFE) as u16,
            self.bit_mode.bpp(),
            nds_g2d::CharacterLayout::Character,
            self.data.clone(),
        )
    }
}

/// Table 4-3: the `ATTR` block (one palette number per character, editor only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttrBlock {
    pub width: u32,
    pub height: u32,
    /// `AttrData`: `width * height` palette numbers.
    pub data: Vec<u8>,
    /// Zero padding to 4 bytes (not in the table; the corpus has it whenever
    /// `width * height` is not a multiple of 4).
    pub padding: Vec<u8>,
}

impl AttrBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "ATTR");
        let width = r.u32()?;
        let height = r.u32()?;
        let n = (width as usize)
            .checked_mul(height as usize)
            .ok_or(field("ATTR size", width as u64))?;
        let data = r.take(n)?.to_vec();
        let padding = padding(&mut r, n, "ATTR padding")?;
        Ok(Self {
            width,
            height,
            data,
            padding,
        })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.width);
        o.put32(self.height);
        o.extend_from_slice(&self.data);
        o.extend_from_slice(&self.padding);
        o
    }
}

/// Table 5-2: the `PALT` block of an ncl file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaltBlock {
    /// `PaletteColorNumber`: 16 or 256.
    pub color_number: u32,
    /// `PaletteNumber`: 16, 1 or 16.
    pub palette_number: u32,
    /// `PaletteData`: BGR555 colors, `color_number * palette_number` of them.
    pub colors: Vec<u16>,
}

impl PaltBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "PALT");
        let color_number = r.u32()?;
        let palette_number = r.u32()?;
        // Table 5-2 lists only the three modes; anything else is rejected.
        if !matches!(
            (color_number, palette_number),
            (16, 16) | (256, 1) | (256, 16)
        ) {
            return Err(field(
                "PALT mode",
                ((color_number as u64) << 32) | palette_number as u64,
            ));
        }
        let n = (color_number * palette_number) as usize;
        if r.left() != n * 2 {
            return Err(field("PALT PaletteData size", r.left() as u64));
        }
        let colors = r
            .rest()
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        Ok(Self {
            color_number,
            palette_number,
            colors,
        })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.color_number);
        o.put32(self.palette_number);
        for &c in &self.colors {
            o.put16(c);
        }
        o
    }
}

/// Table 6-2: the `SCRN` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrnBlock {
    /// `ScreenWidth`, in characters.
    pub width: u32,
    /// `ScreenHeight`, in characters.
    pub height: u32,
    /// `RotateMode`: 0 for text BG, nonzero for affine BG.
    pub rotate_mode: u32,
    pub bit_mode: BitMode,
    /// `ScreenData`: `width * height` entries, 16-bit (text / affine-extended) or 8-bit
    /// (affine), row-major.
    pub data: Vec<u8>,
    /// Padding to 4 bytes after 8-bit affine data.
    pub padding: Vec<u8>,
}

impl ScrnBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "SCRN");
        let width = r.u32()?;
        let height = r.u32()?;
        let rotate_mode = r.u32()?;
        let raw = r.u32()?;
        let bit_mode = BitMode::from_u32(raw).ok_or(field("SCRN BitMode", raw as u64))?;
        // 16-bit entries for text BG and for affine-extended BG (an affine screen in the
        // extended 8-bit mode, 256 colors x 16 palettes); 8-bit names for plain affine.
        let unit = if rotate_mode == 0 || bit_mode == BitMode::Color256x16 {
            2
        } else {
            1
        };
        let n = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(unit))
            .ok_or(field("SCRN size", width as u64))?;
        let data = r.take(n)?.to_vec();
        let padding = padding(&mut r, n, "SCRN padding")?;
        Ok(Self {
            width,
            height,
            rotate_mode,
            bit_mode,
            data,
            padding,
        })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.width);
        o.put32(self.height);
        o.put32(self.rotate_mode);
        o.put32(self.bit_mode.to_u32());
        o.extend_from_slice(&self.data);
        o.extend_from_slice(&self.padding);
        o
    }

    /// True for an affine BG screen.
    pub fn is_affine(&self) -> bool {
        self.rotate_mode != 0
    }

    /// True when the entries are 8-bit character names (affine BG not in the extended
    /// 8-bit mode); otherwise they are 16-bit entries with flips and a palette.
    pub fn eight_bit_names(&self) -> bool {
        self.is_affine() && self.bit_mode != BitMode::Color256x16
    }

    /// The entries in row-major order; affine names are widened with no attributes.
    pub fn entries(&self) -> Vec<nds_g2d::ScreenEntry> {
        if self.eight_bit_names() {
            self.data
                .iter()
                .map(|&n| nds_g2d::ScreenEntry {
                    char_name: n as u16,
                    ..Default::default()
                })
                .collect()
        } else {
            self.data
                .chunks_exact(2)
                .map(|c| nds_g2d::ScreenEntry::from_u16(u16::from_le_bytes([c[0], c[1]])))
                .collect()
        }
    }
}

/// Table 6-3: the `CLRF` clear-flag block (one bit per screen position).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClrfBlock {
    pub width: u32,
    pub height: u32,
    /// `ClearFlagData`: `ceil(width * height / 8)` bytes plus padding to 4.
    pub flags: Vec<u8>,
}

impl ClrfBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "CLRF");
        let width = r.u32()?;
        let height = r.u32()?;
        let bits = (width as usize)
            .checked_mul(height as usize)
            .ok_or(field("CLRF size", width as u64))?;
        let bytes = bits.div_ceil(8);
        // The bit order inside a byte is not given by the tables; the flags are kept as
        // bytes. Length: the bytes the bits need, rounded up to 4 (as in the corpus).
        if r.left() != bytes + pad4(bytes) {
            return Err(field("CLRF ClearFlagData size", r.left() as u64));
        }
        Ok(Self {
            width,
            height,
            flags: r.rest().to_vec(),
        })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.width);
        o.put32(self.height);
        o.extend_from_slice(&self.flags);
        o
    }
}

/// Table 6-5: the `GRID` screen-grid block (format 1.02).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridBlock {
    /// `ScrGridMode`: 0 off, 1 on.
    pub mode: u32,
    pub size_x: u16,
    pub size_y: u16,
    pub ex0: u32,
    pub ex1: u32,
}

impl GridBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "GRID");
        let g = Self {
            mode: r.u32()?,
            size_x: r.u16()?,
            size_y: r.u16()?,
            ex0: r.u32()?,
            ex1: r.u32()?,
        };
        r.end()?;
        Ok(g)
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.mode);
        o.put16(self.size_x);
        o.put16(self.size_y);
        o.put32(self.ex0);
        o.put32(self.ex1);
        o
    }
}

/// One `ExtendedScreenData` word (Table 6-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ExtendedEntry {
    pub raw: u32,
}

impl ExtendedEntry {
    /// D0–D15: extended character number.
    pub fn char_name(self) -> u16 {
        self.raw as u16
    }
    /// D16–D23: extended color palette number.
    pub fn palette(self) -> u8 {
        (self.raw >> 16) as u8
    }
    /// D26.
    pub fn h_flip(self) -> bool {
        self.raw & 0x0400_0000 != 0
    }
    /// D27.
    pub fn v_flip(self) -> bool {
        self.raw & 0x0800_0000 != 0
    }
}

/// Table 6-6: the `ESCR` extended screen block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EscrBlock {
    pub width: u32,
    pub height: u32,
    /// `ExtendedClearCode`.
    pub clear_code: u32,
    pub reserved: u32,
    /// `width * height` words, row-major.
    pub entries: Vec<ExtendedEntry>,
}

impl EscrBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "ESCR");
        let width = r.u32()?;
        let height = r.u32()?;
        let clear_code = r.u32()?;
        let reserved = r.u32()?;
        let n = (width as usize)
            .checked_mul(height as usize)
            .ok_or(field("ESCR size", width as u64))?;
        if r.left() / 4 != n || !r.left().is_multiple_of(4) {
            return Err(field("ESCR ExtendedScreenData size", r.left() as u64));
        }
        let entries = r
            .rest()
            .chunks_exact(4)
            .map(|c| ExtendedEntry {
                raw: u32::from_le_bytes([c[0], c[1], c[2], c[3]]),
            })
            .collect();
        Ok(Self {
            width,
            height,
            clear_code,
            reserved,
            entries,
        })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.width);
        o.put32(self.height);
        o.put32(self.clear_code);
        o.put32(self.reserved);
        for e in &self.entries {
            o.put32(e.raw);
        }
        o
    }
}

/// `LINK`, `CMNT` and the other string blocks: a string ended by 0x00 and padded with
/// 0x00 to 4 bytes (Tables 4-4, 4-5 and their counterparts in every chapter).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextBlock {
    /// The bytes before the first 0x00 (Shift_JIS or ASCII, as written by the tool).
    pub text: Vec<u8>,
    /// The terminator and padding, as stored.
    pub padding: Vec<u8>,
}

impl TextBlock {
    pub(crate) fn parse(p: &[u8]) -> Self {
        let end = p.iter().position(|&c| c == 0).unwrap_or(p.len());
        Self {
            text: p[..end].to_vec(),
            padding: p[end..].to_vec(),
        }
    }

    /// The text, decoded lossily as UTF-8 (link names are ASCII paths).
    pub fn as_lossy_str(&self) -> String {
        String::from_utf8_lossy(&self.text).into_owned()
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = self.text.clone();
        o.extend_from_slice(&self.padding);
        o
    }

    /// A string block for `text`, terminated and padded to 4 bytes.
    pub fn new(text: &[u8]) -> Self {
        let pad = 1 + pad4(text.len() + 1);
        Self {
            text: text.to_vec(),
            padding: vec![0; pad],
        }
    }
}

/// One comment of a comment list (`CommentSize`, `CommentData`, padding).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    /// `CommentSize` bytes: the comment, its terminator and padding.
    pub data: Vec<u8>,
}

impl Comment {
    /// The bytes before the first 0x00.
    pub fn text(&self) -> &[u8] {
        let end = self
            .data
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(self.data.len());
        &self.data[..end]
    }

    fn parse(r: &mut Rd<'_>) -> Result<Self> {
        let n = r.count(1)?;
        // "Stores the size of the comment, including padding … to maintain 4-byte
        // alignment for each comment" (Tables 7-12 to 7-14, 8-10 to 8-12).
        if n % 4 != 0 {
            return Err(field("CommentSize", n as u64));
        }
        Ok(Self {
            data: r.take(n)?.to_vec(),
        })
    }

    fn write(&self, o: &mut Vec<u8>) {
        o.put32(self.data.len() as u32);
        o.extend_from_slice(&self.data);
    }
}

/// Tables 7-12 / 7-13 / 8-10 / 8-11: `CCMT` and `ECMT`, a counted list of comments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentList {
    pub comments: Vec<Comment>,
}

impl CommentList {
    pub(crate) fn parse(p: &[u8], what: &'static str) -> Result<Self> {
        let mut r = Rd::new(p, what);
        let n = r.count(4)?;
        let mut comments = Vec::with_capacity(n);
        for _ in 0..n {
            comments.push(Comment::parse(&mut r)?);
        }
        r.end()?;
        Ok(Self { comments })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.comments.len() as u32);
        for c in &self.comments {
            c.write(&mut o);
        }
        o
    }
}

/// Tables 7-14 / 8-12: `FCMT`, per-animation lists of frame comments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameCommentList {
    pub animations: Vec<Vec<Comment>>,
}

impl FrameCommentList {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "FCMT");
        let n = r.count(4)?;
        let mut animations = Vec::with_capacity(n);
        for _ in 0..n {
            let m = r.count(4)?;
            let mut v = Vec::with_capacity(m);
            for _ in 0..m {
                v.push(Comment::parse(&mut r)?);
            }
            animations.push(v);
        }
        r.end()?;
        Ok(Self { animations })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.animations.len() as u32);
        for a in &self.animations {
            o.put32(a.len() as u32);
            for c in a {
                c.write(&mut o);
            }
        }
        o
    }
}

/// Tables 7-15 / 8-13: one color label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorLabel {
    /// `Color`: RGB, used when `index` is 0xFF.
    pub rgb: [u8; 3],
    /// `Index`: 0 none, 1 red … 7 purple, 0xFF use `rgb`.
    pub index: u8,
}

/// `CLBL`: color labels, one per cell (nce) or multicell (nmc).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorLabels {
    pub labels: Vec<ColorLabel>,
}

impl ColorLabels {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "CLBL");
        let n = r.count(4)?;
        let mut labels = Vec::with_capacity(n);
        for _ in 0..n {
            let b = r.take(4)?;
            labels.push(ColorLabel {
                rgb: [b[0], b[1], b[2]],
                index: b[3],
            });
        }
        r.end()?;
        Ok(Self { labels })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.labels.len() as u32);
        for l in &self.labels {
            o.extend_from_slice(&l.rgb);
            o.push(l.index);
        }
        o
    }
}

/// Tables 7-10 / 8-8: `LABL`, fixed 64-byte animation labels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelBlock {
    pub labels: Vec<[u8; 64]>,
}

impl LabelBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "LABL");
        let n = r.count(64)?;
        let mut labels = Vec::with_capacity(n);
        for _ in 0..n {
            let mut l = [0u8; 64];
            l.copy_from_slice(r.take(64)?);
            labels.push(l);
        }
        r.end()?;
        Ok(Self { labels })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.labels.len() as u32);
        for l in &self.labels {
            o.extend_from_slice(l);
        }
        o
    }

    /// Label `i` up to its first 0x00, decoded lossily.
    pub fn label(&self, i: usize) -> Option<String> {
        self.labels.get(i).map(|l| {
            let end = l.iter().position(|&c| c == 0).unwrap_or(64);
            String::from_utf8_lossy(&l[..end]).into_owned()
        })
    }
}

/// Table 7-2: one OBJ of a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CellObj {
    pub x: i16,
    pub y: i16,
    /// `OAMRsMode`: 1 = affine.
    pub rs_mode: u8,
    /// `OAMRsParam`: affine parameter number.
    pub rs_param: u8,
    pub h_flip: u8,
    pub v_flip: u8,
    /// `OAMRsDEnable`: double-size affine.
    pub rs_double: u8,
    /// `OAMObjMode`: 0 normal, 1 semi-transparent ("opaque" in the English table), 2 window.
    pub obj_mode: u8,
    pub mosaic: u8,
    /// `OAMColorMode`: 0 16-color, nonzero 256-color.
    pub color_mode: u8,
    /// `OAMShape`: 0 square, 1 wide, 2 tall.
    pub shape: u8,
    /// `OAMSize`: 0–3.
    pub size: u8,
    pub priority: u8,
    /// `OAMColorParam`: palette number.
    pub color_param: u8,
    /// `OAMCharName`: starting character (meaning depends on the mapping mode).
    pub char_name: u16,
    /// `Padding` (2 bytes).
    pub padding: [u8; 2],
}

impl CellObj {
    /// OBJ width and height in pixels from shape and size (Table 7-2); `None` for the
    /// prohibited shape 3.
    pub fn dimensions(&self) -> Option<(u32, u32)> {
        const T: [[(u32, u32); 4]; 3] = [
            [(8, 8), (16, 16), (32, 32), (64, 64)],
            [(16, 8), (32, 8), (32, 16), (64, 32)],
            [(8, 16), (8, 32), (16, 32), (32, 64)],
        ];
        T.get(self.shape as usize)?.get(self.size as usize).copied()
    }

    fn parse(r: &mut Rd<'_>) -> Result<Self> {
        let x = r.i16()?;
        let y = r.i16()?;
        let b = r.take(12)?;
        let char_name = r.u16()?;
        let p = r.take(2)?;
        Ok(Self {
            x,
            y,
            rs_mode: b[0],
            rs_param: b[1],
            h_flip: b[2],
            v_flip: b[3],
            rs_double: b[4],
            obj_mode: b[5],
            mosaic: b[6],
            color_mode: b[7],
            shape: b[8],
            size: b[9],
            priority: b[10],
            color_param: b[11],
            char_name,
            padding: [p[0], p[1]],
        })
    }

    fn write(&self, o: &mut Vec<u8>) {
        o.put16(self.x as u16);
        o.put16(self.y as u16);
        o.extend_from_slice(&[
            self.rs_mode,
            self.rs_param,
            self.h_flip,
            self.v_flip,
            self.rs_double,
            self.obj_mode,
            self.mosaic,
            self.color_mode,
            self.shape,
            self.size,
            self.priority,
            self.color_param,
        ]);
        o.put16(self.char_name);
        o.extend_from_slice(&self.padding);
    }
}

/// Table 7-2: the `CELL` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellBlock {
    pub cells: Vec<Vec<CellObj>>,
}

impl CellBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "CELL");
        let n = r.count(4)?;
        let mut cells = Vec::with_capacity(n);
        for _ in 0..n {
            let m = r.count(20)?;
            let mut objs = Vec::with_capacity(m);
            for _ in 0..m {
                objs.push(CellObj::parse(&mut r)?);
            }
            cells.push(objs);
        }
        r.end()?;
        Ok(Self { cells })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.cells.len() as u32);
        for c in &self.cells {
            o.put32(c.len() as u32);
            for obj in c {
                obj.write(&mut o);
            }
        }
        o
    }
}

/// Tables 7-3 / 7-4 / 8-4: `CNUM` and `GRP `, a nested list of `u32` (per cell, per
/// OBJ; or per multicell, per cell animation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NestedU32 {
    pub groups: Vec<Vec<u32>>,
}

impl NestedU32 {
    pub(crate) fn parse(p: &[u8], what: &'static str) -> Result<Self> {
        let mut r = Rd::new(p, what);
        let n = r.count(4)?;
        let mut groups = Vec::with_capacity(n);
        for _ in 0..n {
            let m = r.count(4)?;
            let mut v = Vec::with_capacity(m);
            for _ in 0..m {
                v.push(r.u32()?);
            }
            groups.push(v);
        }
        r.end()?;
        Ok(Self { groups })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.groups.len() as u32);
        for g in &self.groups {
            o.put32(g.len() as u32);
            for &v in g {
                o.put32(v);
            }
        }
        o
    }

    /// The group sizes, for cross-checking against `CELL` / `MCEL`.
    pub fn shape(&self) -> Vec<usize> {
        self.groups.iter().map(Vec::len).collect()
    }
}

/// One frame of a cell or multicell animation (Tables 7-5 / 8-5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimFrame {
    /// `CellIndex` / `MultiCellIndex`.
    pub index: u16,
    pub wait_frames: u16,
    /// `…AffineParamRot` (float).
    pub rotation: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    /// `…TranslocateX`.
    pub translate_x: i32,
    pub translate_y: i32,
}

/// One cell or multicell animation.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    /// `…AnimLabelIndex`.
    pub label_index: u32,
    /// `…AnimCmntIndex`: index into `ECMT` (starts at 1 before format 1.03).
    pub comment_index: u32,
    pub frames: Vec<AnimFrame>,
}

/// Tables 7-5 / 8-5: `ANIM`.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimBlock {
    pub animations: Vec<Animation>,
}

impl AnimBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "ANIM");
        let n = r.count(12)?;
        let mut animations = Vec::with_capacity(n);
        for _ in 0..n {
            let label_index = r.u32()?;
            let comment_index = r.u32()?;
            let m = r.count(24)?;
            let mut frames = Vec::with_capacity(m);
            for _ in 0..m {
                frames.push(AnimFrame {
                    index: r.u16()?,
                    wait_frames: r.u16()?,
                    rotation: r.f32()?,
                    scale_x: r.f32()?,
                    scale_y: r.f32()?,
                    translate_x: r.i32()?,
                    translate_y: r.i32()?,
                });
            }
            animations.push(Animation {
                label_index,
                comment_index,
                frames,
            });
        }
        r.end()?;
        Ok(Self { animations })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.animations.len() as u32);
        for a in &self.animations {
            o.put32(a.label_index);
            o.put32(a.comment_index);
            o.put32(a.frames.len() as u32);
            for f in &a.frames {
                o.put16(f.index);
                o.put16(f.wait_frames);
                o.put32(f.rotation.to_bits());
                o.put32(f.scale_x.to_bits());
                o.put32(f.scale_y.to_bits());
                o.put32(f.translate_x as u32);
                o.put32(f.translate_y as u32);
            }
        }
        o
    }
}

/// `…AnimLoopMode` (Tables 7-6 / 8-6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoopMode {
    Stop,
    Loop,
    /// Not supported by NITRO-CHARACTER (1.0.7 note).
    Reverse,
    /// Not supported by NITRO-CHARACTER (1.0.7 note).
    ReverseLoop,
}

impl LoopMode {
    pub fn from_u32(v: u32) -> Option<Self> {
        match v {
            0 => Some(Self::Stop),
            1 => Some(Self::Loop),
            2 => Some(Self::Reverse),
            3 => Some(Self::ReverseLoop),
            _ => None,
        }
    }

    pub fn to_u32(self) -> u32 {
        match self {
            Self::Stop => 0,
            Self::Loop => 1,
            Self::Reverse => 2,
            Self::ReverseLoop => 3,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Loop => "loop",
            Self::Reverse => "reverse",
            Self::ReverseLoop => "reverse_loop",
        }
    }
}

/// One animation's playback control.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimControl {
    pub loop_mode: LoopMode,
    pub loop_start_frame: u32,
    /// Playback speed (1.0 = normal).
    pub speed: f32,
}

/// Tables 7-6 / 8-6: `ACTL`.
#[derive(Debug, Clone, PartialEq)]
pub struct ActlBlock {
    pub controls: Vec<AnimControl>,
}

impl ActlBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "ACTL");
        let n = r.count(12)?;
        let mut controls = Vec::with_capacity(n);
        for _ in 0..n {
            let raw = r.u32()?;
            let loop_mode = LoopMode::from_u32(raw).ok_or(field("ACTL LoopMode", raw as u64))?;
            controls.push(AnimControl {
                loop_mode,
                loop_start_frame: r.u32()?,
                speed: r.f32()?,
            });
        }
        r.end()?;
        Ok(Self { controls })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.controls.len() as u32);
        for c in &self.controls {
            o.put32(c.loop_mode.to_u32());
            o.put32(c.loop_start_frame);
            o.put32(c.speed.to_bits());
        }
        o
    }
}

/// `MappingMode` (Table 7-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CellMapping {
    Map2d,
    Map1d32k,
    Map1d64k,
    Map1d128k,
    Map1d256k,
}

impl CellMapping {
    pub fn from_u32(v: u32) -> Option<Self> {
        match v {
            0 => Some(Self::Map2d),
            1 => Some(Self::Map1d32k),
            2 => Some(Self::Map1d64k),
            3 => Some(Self::Map1d128k),
            4 => Some(Self::Map1d256k),
            _ => None,
        }
    }

    pub fn to_u32(self) -> u32 {
        match self {
            Self::Map2d => 0,
            Self::Map1d32k => 1,
            Self::Map1d64k => 2,
            Self::Map1d128k => 3,
            Self::Map1d256k => 4,
        }
    }

    pub fn is_1d(self) -> bool {
        self != Self::Map2d
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Map2d => "2d",
            Self::Map1d32k => "1d_32k",
            Self::Map1d64k => "1d_64k",
            Self::Map1d128k => "1d_128k",
            Self::Map1d256k => "1d_256k",
        }
    }
}

/// Table 7-7: `MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeBlock {
    pub mapping: CellMapping,
    /// `CompressionMode`: 0 off, 1 object compression on.
    pub compression: u32,
}

impl ModeBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "MODE");
        let raw = r.u32()?;
        let mapping = CellMapping::from_u32(raw).ok_or(field("MODE MappingMode", raw as u64))?;
        let compression = r.u32()?;
        if compression > 1 {
            return Err(field("MODE CompressionMode", compression as u64));
        }
        r.end()?;
        Ok(Self {
            mapping,
            compression,
        })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.mapping.to_u32());
        o.put32(self.compression);
        o
    }
}

/// Table 7-8: the `CHAR` block of an nce file (characters cut out for 1D mapping).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Char1dBlock {
    /// One entry per cell (a single entry with object compression on): the cell's
    /// characters, `CharSize` bytes.
    pub cells: Vec<Vec<u8>>,
}

impl Char1dBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "nce CHAR");
        let n = r.count(4)?;
        let mut cells = Vec::with_capacity(n);
        for _ in 0..n {
            let size = r.count(1)?;
            cells.push(r.take(size)?.to_vec());
        }
        r.end()?;
        Ok(Self { cells })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.cells.len() as u32);
        for c in &self.cells {
            o.put32(c.len() as u32);
            o.extend_from_slice(c);
        }
        o
    }
}

/// One cell animation placed in a multicell (Table 8-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MultiCellNode {
    pub x: i32,
    pub y: i32,
    /// `CellAnimLabelIndex`: the nce cell animation with this label index.
    pub label_index: u32,
}

/// Table 8-2: `MCEL`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McelBlock {
    pub multicells: Vec<Vec<MultiCellNode>>,
}

impl McelBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "MCEL");
        let n = r.count(4)?;
        let mut multicells = Vec::with_capacity(n);
        for _ in 0..n {
            let m = r.count(12)?;
            let mut v = Vec::with_capacity(m);
            for _ in 0..m {
                v.push(MultiCellNode {
                    x: r.i32()?,
                    y: r.i32()?,
                    label_index: r.u32()?,
                });
            }
            multicells.push(v);
        }
        r.end()?;
        Ok(Self { multicells })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.multicells.len() as u32);
        for m in &self.multicells {
            o.put32(m.len() as u32);
            for n in m {
                o.put32(n.x as u32);
                o.put32(n.y as u32);
                o.put32(n.label_index);
            }
        }
        o
    }
}

/// One cell animation's control inside a multicell (Table 8-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeControl {
    /// `CellAnimVisibility`: 0 hidden, 1 shown.
    pub visibility: u32,
    /// `CellAnimPlayMode`: 0 reset, 1 continue, 2 pause (not supported by the tool).
    pub play_mode: u32,
}

/// Table 8-3: `CCTL`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CctlBlock {
    pub multicells: Vec<Vec<NodeControl>>,
}

impl CctlBlock {
    pub(crate) fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "CCTL");
        let n = r.count(4)?;
        let mut multicells = Vec::with_capacity(n);
        for _ in 0..n {
            let m = r.count(8)?;
            let mut v = Vec::with_capacity(m);
            for _ in 0..m {
                let visibility = r.u32()?;
                let play_mode = r.u32()?;
                if play_mode > 2 {
                    return Err(field("CCTL CellAnimPlayMode", play_mode as u64));
                }
                v.push(NodeControl {
                    visibility,
                    play_mode,
                });
            }
            multicells.push(v);
        }
        r.end()?;
        Ok(Self { multicells })
    }

    pub(crate) fn write(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.put32(self.multicells.len() as u32);
        for m in &self.multicells {
            o.put32(m.len() as u32);
            for c in m {
                o.put32(c.visibility);
                o.put32(c.play_mode);
            }
        }
        o
    }
}

/// `CLRC` (Table 6-4): a single `u32`.
pub(crate) fn parse_u32_block(p: &[u8], what: &'static str) -> Result<u32> {
    let mut r = Rd::new(p, what);
    let v = r.u32()?;
    r.end()?;
    Ok(v)
}
