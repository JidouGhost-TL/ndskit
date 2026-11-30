//! NCLR (and the older NCPR) color palette files: `PLTT` palette data and the optional
//! `PCMP` palette compression table.
//!
//! Source: `NNS_G2DRuntime-BinaryFormat.pdf` §6 and `g2d_Character_data.h` —
//! `NNSG2dPaletteData` (`fmt:GXTexFmt, bExtendedPlt:BOOL, szByte:u32, pRawData:offset`)
//! and `NNSG2dPaletteCompressInfo` (`numPalette:u16, pad16:u16, pPlttIdxTbl:offset`).
//! Offsets are relative to the start of the structure that holds them (the block payload).
#[allow(unused_imports)]
use crate::prelude::*;

use crate::error::{need, u16_at, u32_at, G2dError, Result};
use crate::frame::{parse_frame, stored, write_frame, Frame, RawBlock};
use crate::TexFmt;
use nds_nitro::ParseOptions;

/// `NNS_G2D_BINFILE_SIG_PALETTEDATA`.
pub const SIG_NCLR: [u8; 4] = *b"NCLR";
/// `NNS_G2D_BINFILE_SIG_PALETTEDATA_OLD`.
pub const SIG_NCPR: [u8; 4] = *b"NCPR";
/// `NNS_G2D_BINBLK_SIG_PALETTEDATA`.
pub const BLOCK_PLTT: [u8; 4] = *b"PLTT";
/// `NNS_G2D_BINBLK_SIG_PALETTECOMPINFO`.
pub const BLOCK_PCMP: [u8; 4] = *b"PCMP";
/// `NNS_G2D_NCLR_MAJOR_VER`/`MINOR_VER` 1.0.
pub const NCLR_VERSION: u16 = 0x0100;
/// `NNS_G2D_DUMMY_DATA16`, the value converters write into `pad16`.
pub const PAD16: u16 = 0xBEEF;

const PLTT_HEADER: usize = 16;
/// `NNSG2dPaletteData` without `pRawData` ([`PaletteData::short_header`]).
const PLTT_SHORT_HEADER: usize = 12;
const PCMP_HEADER: usize = 8;

/// `NNSG2dPaletteData`: the palette colors of a `PLTT` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteData {
    /// `fmt`: the texture/character format the palette serves (`PLTT16`, `PLTT256`, ...).
    pub format: TexFmt,
    /// `bExtendedPlt` as stored (a `BOOL`: 0 or 1).
    pub extended: u32,
    /// `szByte` as stored. Converters do not always keep it equal to the color data
    /// length (compressed palettes record the uncompressed size or zero), so the colors
    /// are the whole data area and this field is kept separately.
    pub size_bytes: u32,
    /// `pRawData`: offset of the colors from the start of the structure (normally 16).
    /// 12 when the structure has no `pRawData` field ([`PaletteData::short_header`]).
    pub data_offset: u32,
    /// The structure ends after `szByte`: no `pRawData` field, the colors follow at
    /// offset 12. Corpus-derived (version 1.0 files); accepted only when `szByte` is
    /// exactly the 12-byte-header data area, so the reading is unambiguous.
    pub short_header: bool,
    /// Bytes between the 16-byte structure and `pRawData` (normally none).
    pub gap: Vec<u8>,
    /// BGR555 colors (`GXRgb`), bit 15 as stored.
    pub colors: Vec<u16>,
    /// A final odd byte in the data area, if any.
    pub odd_byte: Option<u8>,
}

/// A `fmt` word whose low half is a palette-using `GXTexFmt` and whose upper half is
/// non-zero. Corpus-derived: one converter family writes `0x000A0004` into 16-color
/// palettes. The runtime never validates the word: the SDK palette loader found in our
/// decompiles compares the whole 32-bit `fmt` with `GX_TEXFMT_PLTT16` (stride 0x20,
/// otherwise 0x200), and the game code that reads these palettes copies 16 colors from
/// `pRawData` without testing `fmt`.
/// Such a word is kept as [`TexFmt::Other`], so it writes back unchanged and its colors
/// form one palette.
pub(crate) fn fmt_upper_half_variant(v: u32) -> bool {
    v >> 16 != 0
        && !matches!(
            TexFmt::from_u32(v & 0xFFFF),
            TexFmt::None | TexFmt::Other(_)
        )
}

impl PaletteData {
    /// True when `fmt` is a known format with a non-zero upper half (see
    /// [`fmt_upper_half_variant`]); [`PaletteData::format`] is then [`TexFmt::Other`].
    pub fn fmt_upper_half(&self) -> bool {
        matches!(self.format, TexFmt::Other(v) if fmt_upper_half_variant(v))
    }

    /// A palette from colors with a standard header.
    pub fn new(format: TexFmt, extended: bool, colors: Vec<u16>) -> Self {
        Self {
            format,
            extended: extended as u32,
            size_bytes: (colors.len() * 2) as u32,
            data_offset: PLTT_HEADER as u32,
            short_header: false,
            gap: Vec::new(),
            colors,
            odd_byte: None,
        }
    }

    /// True when `bExtendedPlt` is set (BG/OBJ extended palettes).
    pub fn is_extended(&self) -> bool {
        self.extended & 0xFFFF != 0
    }

    /// The palette-slot mask some converters store in the upper half of `bExtendedPlt`
    /// (corpus-derived): bit `k` set means the data holds palette number `k`, and the
    /// stored palettes fill the set bits in order. Read only by
    /// [`PaletteFile::parse_with`] with relaxed options, and only when the number of set
    /// bits equals the number of stored palettes; `None` otherwise.
    pub fn slot_mask(&self) -> Option<u16> {
        let m = (self.extended >> 16) as u16;
        (m != 0).then_some(m)
    }

    /// Colors per palette for this format: 16 for `PLTT16`, 256 for `PLTT256`, 4 for
    /// `PLTT4`, 32 for `A3I5`, 8 for `A5I3`; otherwise all colors form one palette.
    pub fn colors_per_palette(&self) -> usize {
        match self.format {
            TexFmt::Pltt4 => 4,
            TexFmt::Pltt16 => 16,
            TexFmt::Pltt256 => 256,
            TexFmt::A3I5 => 32,
            TexFmt::A5I3 => 8,
            _ => self.colors.len().max(1),
        }
    }

    /// Number of whole or partial palettes in the data.
    pub fn palette_count(&self) -> usize {
        self.colors.len().div_ceil(self.colors_per_palette())
    }

    /// Colors of palette `index` (may be short for the last palette).
    pub fn palette(&self, index: usize) -> &[u16] {
        let n = self.colors_per_palette();
        let start = (index * n).min(self.colors.len());
        let end = (start + n).min(self.colors.len());
        &self.colors[start..end]
    }

    fn parse(payload: &[u8], slot_mask: bool) -> Result<Self> {
        let p = Self::parse_fields(payload, slot_mask)?;
        if let Some(m) = p.slot_mask() {
            let n = p.colors_per_palette().max(1);
            let palettes = p.colors.len().div_ceil(n);
            if m.count_ones() as usize != palettes {
                return Err(G2dError::Field {
                    what: "PLTT bExtendedPlt",
                    value: p.extended as u64,
                });
            }
        }
        Ok(p)
    }

    fn parse_fields(payload: &[u8], slot_mask: bool) -> Result<Self> {
        need("PLTT", payload, PLTT_SHORT_HEADER)?;
        let format = TexFmt::from_u32(u32_at(payload, 0));
        if let TexFmt::Other(v) = format {
            if !fmt_upper_half_variant(v) {
                return Err(G2dError::Field {
                    what: "PLTT fmt",
                    value: v as u64,
                });
            }
        }
        let extended = u32_at(payload, 4);
        if extended > 1 && !(slot_mask && extended & 0xFFFF <= 1) {
            return Err(G2dError::Field {
                what: "PLTT bExtendedPlt",
                value: extended as u64,
            });
        }
        let size_bytes = u32_at(payload, 8);
        let data_offset = if payload.len() >= PLTT_HEADER {
            u32_at(payload, 12)
        } else {
            0
        };
        let off = data_offset as usize;
        if (off < PLTT_HEADER || off > payload.len())
            && size_bytes as usize == payload.len() - PLTT_SHORT_HEADER
            && size_bytes > 0
        {
            return Ok(Self::colors_from(
                format,
                extended,
                size_bytes,
                PLTT_SHORT_HEADER as u32,
                true,
                Vec::new(),
                &payload[PLTT_SHORT_HEADER..],
            ));
        }
        if off < PLTT_HEADER || off > payload.len() {
            return Err(G2dError::Field {
                what: "PLTT pRawData",
                value: data_offset as u64,
            });
        }
        Ok(Self::colors_from(
            format,
            extended,
            size_bytes,
            data_offset,
            false,
            payload[PLTT_HEADER..off].to_vec(),
            &payload[off..],
        ))
    }

    fn colors_from(
        format: TexFmt,
        extended: u32,
        size_bytes: u32,
        data_offset: u32,
        short_header: bool,
        gap: Vec<u8>,
        data: &[u8],
    ) -> Self {
        let (even, odd) = data.split_at(data.len() & !1);
        Self {
            format,
            extended,
            size_bytes,
            data_offset,
            short_header,
            gap,
            colors: even
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect(),
            odd_byte: odd.first().copied(),
        }
    }

    fn payload(&self) -> Vec<u8> {
        let mut p = Vec::with_capacity(PLTT_HEADER + self.gap.len() + self.colors.len() * 2 + 1);
        p.extend_from_slice(&self.format.to_u32().to_le_bytes());
        p.extend_from_slice(&self.extended.to_le_bytes());
        p.extend_from_slice(&self.size_bytes.to_le_bytes());
        if !self.short_header {
            p.extend_from_slice(&self.data_offset.to_le_bytes());
        }
        p.extend_from_slice(&self.gap);
        for c in &self.colors {
            p.extend_from_slice(&c.to_le_bytes());
        }
        p.extend(self.odd_byte);
        p
    }
}

/// `NNSG2dPaletteCompressInfo`: which original palette numbers a compressed palette
/// keeps. Compressed palette `i` was palette number `indices[i]` before `-pcm` packing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteCompressInfo {
    /// The `pPlttIdxTbl` table: original palette number of each stored palette.
    pub indices: Vec<u16>,
    /// `pad16` as stored (normally `0xBEEF`).
    pub pad: u16,
    /// `pPlttIdxTbl`: offset of the table from the start of the structure (normally 8).
    pub table_offset: u32,
    /// Bytes between the 8-byte structure and the table.
    pub gap: Vec<u8>,
    /// Bytes after the table up to the end of the block (alignment).
    pub tail: Vec<u8>,
}

impl PaletteCompressInfo {
    /// A table with standard header and no padding.
    pub fn new(indices: Vec<u16>) -> Self {
        Self {
            indices,
            pad: PAD16,
            table_offset: PCMP_HEADER as u32,
            gap: Vec::new(),
            tail: Vec::new(),
        }
    }

    fn parse(payload: &[u8]) -> Result<Self> {
        need("PCMP", payload, PCMP_HEADER)?;
        let count = u16_at(payload, 0) as usize;
        let pad = u16_at(payload, 2);
        let table_offset = u32_at(payload, 4);
        let off = table_offset as usize;
        if off < PCMP_HEADER || off > payload.len() {
            return Err(G2dError::Field {
                what: "PCMP pPlttIdxTbl",
                value: table_offset as u64,
            });
        }
        let end = off + count * 2;
        need("PCMP palette index table", payload, end)?;
        Ok(Self {
            indices: payload[off..end]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect(),
            pad,
            table_offset,
            gap: payload[PCMP_HEADER..off].to_vec(),
            tail: payload[end..].to_vec(),
        })
    }

    fn payload(&self) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&(self.indices.len() as u16).to_le_bytes());
        p.extend_from_slice(&self.pad.to_le_bytes());
        p.extend_from_slice(&self.table_offset.to_le_bytes());
        p.extend_from_slice(&self.gap);
        for i in &self.indices {
            p.extend_from_slice(&i.to_le_bytes());
        }
        p.extend_from_slice(&self.tail);
        p
    }
}

/// One block of a palette file, in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteBlock {
    Palette(PaletteData),
    Compress(PaletteCompressInfo),
    Other(RawBlock),
}

/// An NCLR (or NCPR) file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteFile {
    pub frame: Frame,
    pub blocks: Vec<PaletteBlock>,
}

impl PaletteFile {
    /// A new NCLR holding one palette (and a compression table when given).
    pub fn new(palette: PaletteData, compress: Option<PaletteCompressInfo>) -> Self {
        let mut blocks = vec![PaletteBlock::Palette(palette)];
        blocks.extend(compress.map(PaletteBlock::Compress));
        Self {
            frame: Frame::new(SIG_NCLR, NCLR_VERSION),
            blocks,
        }
    }

    /// Parse an NCLR or NCPR file. Exactly one `PLTT` block is required; `PCMP` may
    /// appear once; any other block (`UEXT`, `LABL`, unknown) is kept as bytes.
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::parse_with(data, &ParseOptions::strict())
    }

    /// [`Self::parse`] with opt-in framing relaxations
    /// ([`ParseOptions::with_zero_byte_order`], [`ParseOptions::with_missing_blocks`]).
    /// The accepted variant is kept in [`Frame`] and written back.
    pub fn parse_with(data: &[u8], options: &ParseOptions) -> Result<Self> {
        let (mut frame, file) = parse_frame(data, &[&SIG_NCLR, &SIG_NCPR], options)?;
        let last = file.blocks.len().saturating_sub(1);
        let mut blocks = Vec::with_capacity(file.blocks.len());
        let (mut have_pltt, mut have_pcmp) = (false, false);
        for (i, b) in file.blocks.iter().enumerate() {
            if b.kind.is(&BLOCK_PLTT) {
                if have_pltt {
                    return Err(G2dError::DuplicateBlock("PLTT"));
                }
                have_pltt = true;
                let mut payload = b.payload.clone();
                // A last block whose `szByte` runs past the block: the block size was
                // written short, and the colors are the bytes that follow.
                if i == last && payload.len() >= PLTT_HEADER {
                    let off = u32_at(&payload, 12) as usize;
                    let sz = u32_at(&payload, 8) as usize;
                    let avail = payload.len().saturating_sub(off);
                    if off >= PLTT_HEADER && sz > avail {
                        frame.absorb(&mut payload, sz - avail, b.size);
                    }
                }
                blocks.push(PaletteBlock::Palette(PaletteData::parse(
                    &payload,
                    !options.is_strict(),
                )?));
            } else if b.kind.is(&BLOCK_PCMP) {
                if have_pcmp {
                    return Err(G2dError::DuplicateBlock("PCMP"));
                }
                have_pcmp = true;
                blocks.push(PaletteBlock::Compress(PaletteCompressInfo::parse(
                    &b.payload,
                )?));
            } else {
                blocks.push(PaletteBlock::Other(RawBlock {
                    kind: b.kind,
                    payload: b.payload.clone(),
                }));
            }
        }
        if !have_pltt {
            return Err(G2dError::MissingBlock("PLTT"));
        }
        Ok(Self { frame, blocks })
    }

    /// Write the file back. Byte-identical to the parsed input.
    pub fn to_bytes(&self) -> Vec<u8> {
        let blocks: Vec<_> = self
            .blocks
            .iter()
            .map(|b| match b {
                PaletteBlock::Palette(p) => (stored(&BLOCK_PLTT), p.payload()),
                PaletteBlock::Compress(c) => (stored(&BLOCK_PCMP), c.payload()),
                PaletteBlock::Other(r) => (r.kind, r.payload.clone()),
            })
            .collect();
        write_frame(&self.frame, &blocks)
    }

    /// The palette data (the `PLTT` block).
    pub fn palette(&self) -> &PaletteData {
        self.blocks
            .iter()
            .find_map(|b| match b {
                PaletteBlock::Palette(p) => Some(p),
                _ => None,
            })
            .expect("parsed palette files hold a PLTT block")
    }

    /// Mutable palette data.
    pub fn palette_mut(&mut self) -> &mut PaletteData {
        self.blocks
            .iter_mut()
            .find_map(|b| match b {
                PaletteBlock::Palette(p) => Some(p),
                _ => None,
            })
            .expect("parsed palette files hold a PLTT block")
    }

    /// The compression table (`PCMP`), present for `-pcm` output.
    pub fn compress_info(&self) -> Option<&PaletteCompressInfo> {
        self.blocks.iter().find_map(|b| match b {
            PaletteBlock::Compress(c) => Some(c),
            _ => None,
        })
    }

    /// User extension, label and unknown blocks.
    pub fn other_blocks(&self) -> impl Iterator<Item = &RawBlock> {
        self.blocks.iter().filter_map(|b| match b {
            PaletteBlock::Other(r) => Some(r),
            _ => None,
        })
    }

    /// True for the older `NCPR` signature.
    pub fn is_ncpr(&self) -> bool {
        self.frame.signature.is(&SIG_NCPR)
    }

    /// The colors as the hardware would hold them after `NNS_G2dLoadPaletteEx`: with a
    /// `PCMP` table, stored palette `i` is placed at palette number `indices[i]` and the
    /// gaps are zero; without one, the stored colors unchanged.
    pub fn expanded_colors(&self) -> Vec<u16> {
        let p = self.palette();
        let Some(c) = self.compress_info() else {
            let Some(m) = p.slot_mask() else {
                return p.colors.clone();
            };
            // Stored palette i goes to the i-th set bit of the slot mask.
            let n = p.colors_per_palette();
            let slots: Vec<usize> = (0..16).filter(|k| m >> k & 1 != 0).collect();
            let mut out = vec![0u16; (slots.last().copied().unwrap_or(0) + 1) * n];
            for (i, &dst) in slots.iter().enumerate() {
                let src = p.palette(i);
                out[dst * n..dst * n + src.len()].copy_from_slice(src);
            }
            return out;
        };
        let n = p.colors_per_palette();
        let slots = c.indices.iter().map(|&i| i as usize + 1).max().unwrap_or(0);
        let mut out = vec![0u16; slots * n];
        for (i, &dst) in c.indices.iter().enumerate() {
            let src = p.palette(i);
            let d = dst as usize * n;
            out[d..d + src.len()].copy_from_slice(src);
        }
        out
    }
}
