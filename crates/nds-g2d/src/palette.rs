//! NCLR (and the older NCPR) color palette files: `PLTT` palette data and the optional
//! `PCMP` palette compression table.
//!
//! Source: `NNS_G2DRuntime-BinaryFormat.pdf` §6 and `g2d_Character_data.h` —
//! `NNSG2dPaletteData` (`fmt:GXTexFmt, bExtendedPlt:BOOL, szByte:u32, pRawData:offset`)
//! and `NNSG2dPaletteCompressInfo` (`numPalette:u16, pad16:u16, pPlttIdxTbl:offset`).
//! Offsets are relative to the start of the structure that holds them (the block payload).

use crate::error::{need, u16_at, u32_at, G2dError, Result};
use crate::frame::{parse_frame, stored, write_frame, Frame, RawBlock};
use crate::TexFmt;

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
    pub data_offset: u32,
    /// Bytes between the 16-byte structure and `pRawData` (normally none).
    pub gap: Vec<u8>,
    /// BGR555 colors (`GXRgb`), bit 15 as stored.
    pub colors: Vec<u16>,
    /// A final odd byte in the data area, if any.
    pub odd_byte: Option<u8>,
    /// The block `size` field when it differs from the encoded payload (some
    /// non-SDK converters exclude the block header; the colors then continue past it).
    pub declared_block_size: Option<u32>,
}

impl PaletteData {
    /// A palette from colors with a standard header.
    pub fn new(format: TexFmt, extended: bool, colors: Vec<u16>) -> Self {
        Self {
            format,
            extended: extended as u32,
            size_bytes: (colors.len() * 2) as u32,
            data_offset: PLTT_HEADER as u32,
            gap: Vec::new(),
            colors,
            odd_byte: None,
            declared_block_size: None,
        }
    }

    /// True when `bExtendedPlt` is set (BG/OBJ extended palettes).
    pub fn is_extended(&self) -> bool {
        self.extended != 0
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

    fn parse(payload: &[u8], declared: Option<u32>) -> Result<Self> {
        need("PLTT", payload, PLTT_HEADER)?;
        let format = TexFmt::from_u32(u32_at(payload, 0));
        if let TexFmt::Other(v) = format {
            return Err(G2dError::Field {
                what: "PLTT fmt",
                value: v as u64,
            });
        }
        let extended = u32_at(payload, 4);
        if extended > 1 {
            return Err(G2dError::Field {
                what: "PLTT bExtendedPlt",
                value: extended as u64,
            });
        }
        let size_bytes = u32_at(payload, 8);
        let data_offset = u32_at(payload, 12);
        let off = data_offset as usize;
        if off < PLTT_HEADER || off > payload.len() {
            return Err(G2dError::Field {
                what: "PLTT pRawData",
                value: data_offset as u64,
            });
        }
        let data = &payload[off..];
        let (even, odd) = data.split_at(data.len() & !1);
        Ok(Self {
            format,
            extended,
            size_bytes,
            data_offset,
            gap: payload[PLTT_HEADER..off].to_vec(),
            colors: even
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect(),
            odd_byte: odd.first().copied(),
            declared_block_size: declared,
        })
    }

    fn payload(&self) -> Vec<u8> {
        let mut p = Vec::with_capacity(PLTT_HEADER + self.gap.len() + self.colors.len() * 2 + 1);
        p.extend_from_slice(&self.format.to_u32().to_le_bytes());
        p.extend_from_slice(&self.extended.to_le_bytes());
        p.extend_from_slice(&self.size_bytes.to_le_bytes());
        p.extend_from_slice(&self.data_offset.to_le_bytes());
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
        let (mut frame, file) = parse_frame(data, &[&SIG_NCLR, &SIG_NCPR])?;
        let last = file.blocks.len().saturating_sub(1);
        let mut blocks = Vec::with_capacity(file.blocks.len());
        let (mut have_pltt, mut have_pcmp) = (false, false);
        for (i, b) in file.blocks.iter().enumerate() {
            if b.kind.is(&BLOCK_PLTT) {
                if have_pltt {
                    return Err(G2dError::DuplicateBlock("PLTT"));
                }
                have_pltt = true;
                let mut payload = b.payload.to_vec();
                let mut declared = None;
                // A last block whose `szByte` runs past the block into the file slack:
                // the block size was written short; the colors are the following bytes.
                if i == last && payload.len() >= PLTT_HEADER {
                    let off = u32_at(&payload, 12) as usize;
                    let sz = u32_at(&payload, 8) as usize;
                    let avail = payload.len().saturating_sub(off);
                    if off >= PLTT_HEADER && sz > avail && frame.slack.len() >= sz - avail {
                        let extra = sz - avail;
                        payload.extend(frame.slack.drain(..extra));
                        declared = Some(b.size);
                    }
                }
                blocks.push(PaletteBlock::Palette(PaletteData::parse(
                    &payload, declared,
                )?));
            } else if b.kind.is(&BLOCK_PCMP) {
                if have_pcmp {
                    return Err(G2dError::DuplicateBlock("PCMP"));
                }
                have_pcmp = true;
                blocks.push(PaletteBlock::Compress(PaletteCompressInfo::parse(
                    b.payload,
                )?));
            } else {
                blocks.push(PaletteBlock::Other(RawBlock {
                    kind: b.kind,
                    payload: b.payload.to_vec(),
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
        let mut frame = self.frame.clone();
        let mut out = Vec::with_capacity(self.blocks.len());
        for b in &self.blocks {
            match b {
                PaletteBlock::Palette(p) => {
                    let payload = p.payload();
                    if let Some(d) = p.declared_block_size {
                        // Write the stored size and move the overflow back to the slack.
                        let keep = (d as usize).saturating_sub(8).min(payload.len());
                        let mut s = payload[keep..].to_vec();
                        s.extend_from_slice(&frame.slack);
                        frame.slack = s;
                        out.push((stored(&BLOCK_PLTT), payload[..keep].to_vec()));
                    } else {
                        out.push((stored(&BLOCK_PLTT), payload));
                    }
                }
                PaletteBlock::Compress(c) => out.push((stored(&BLOCK_PCMP), c.payload())),
                PaletteBlock::Other(r) => out.push((r.kind, r.payload.clone())),
            }
        }
        write_frame(&frame, &out)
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
            return p.colors.clone();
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
