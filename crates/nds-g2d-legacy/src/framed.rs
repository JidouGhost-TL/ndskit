//! Other NITRO-framed 2D files found in shipped titles that no official document
//! describes: `NTBG` (`.5bg`), `NTPL` (`.5pl`), `NTTX` (`.5tx`), `GRPH`, `BXML`,
//! `DSFT`, `SE3B`, and the layout-like `NTPG`/`NTMC`/`NTLI`, `NCCC`, `NCAO`.
//!
//! All of them carry the NITRO-System 16-byte file header (byte-order mark 0xFEFF, or
//! 0xFFFE for `NCCC`), so [`FramedFile`] models the header exactly and, when the
//! `(kind, size)` block walk succeeds, the blocks; otherwise the body is kept as bytes
//! (`DSFT` and `SE3B` use a longer header whose block sizes do not chain). Writes are
//! exact either way.
//!
//! Typed decoders exist for `NTPL` and `NTBG`:
//! - `NTPL` `PALT`: `u32 count`, `count` BGR555 colors, zero padding to 4 (from the files).
//! - `NTBG`, typed from the retail block readers of the engine family that ships it
//!   (each reader dispatches on the block kind, skips kinds it does not know, and reads
//!   a fixed per-kind header: `PALT` 4 bytes, `BGDT` 0x14, `OBJD` 0x18):
//!   - `PALT`: as `NTPL`; the colors go to the BG/OBJ standard or extended palette.
//!   - `BGDT`: `u8 mode` (0 = 4bpp, 1 = 8bpp, 2 = 8bpp with extended palettes, 0x10 =
//!     256-color bitmap), `u8 screen_size` (the low 2 bits go to the BG control screen
//!     size), `u16 entry_bytes` (2, 4, or 0 for a bitmap), `u32 screen_bytes`, `u16
//!     width, height` (characters), `u16 width2, height2` (not read by any reader),
//!     `u32 char_bytes`, the screen, zero padding to 4, the characters. 2-byte entries
//!     are `GX_SCRFMT_TEXT`; 4-byte entries hold the character name in bits 0–15 and the
//!     text attribute bits (flips, palette) in bits 26–31. A bitmap's "characters" are
//!     `width*8 x height*8` row-major color indices.
//!   - `OBJD`: `u8 format` (0x20 = 4bpp, 0x21 = 8bpp, 0x30 = bitmap OBJ), `u8 shape`
//!     (0x80 | index into the 12 OBJ sizes), `u16` (4), `u32 table_bytes`, `u16 cols,
//!     rows`, `u32` (0), `u16 cols2, rows2`, `u32 char_bytes`, a cols×rows table of u32
//!     cell words (first character in 32-byte units in bits 0–15, palette in bits
//!     28–31), zero padding to 4, the characters (each cell's characters in 1D order).
//!   - `DFPL`: `u32 count`, `count` bytes (0–15), zero padding to 4. No decompiled reader
//!     uses it; one value per tile (the tile's palette number, from the converter).
#[allow(unused_imports)]
use crate::prelude::*;

use nds_g2d::{G2dError, RawBlock, Result, ScreenEntry};
use nds_nitro::{NitroFile, Signature, BLOCK_HEADER_SIZE, FILE_HEADER_SIZE};

use crate::framing::{field, Rd};

/// The 16-byte header exactly as stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredHeader {
    pub signature: Signature,
    pub byte_order: u16,
    pub version: u16,
    pub file_size: u32,
    pub header_size: u16,
    pub data_blocks: u16,
}

/// The body after the header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FramedBody {
    /// A block list that chains from `headerSize` (plus bytes after the last block
    /// inside `fileSize`).
    Blocks {
        blocks: Vec<RawBlock>,
        slack: Vec<u8>,
    },
    /// Bytes from `headerSize` to `fileSize` when the blocks do not chain.
    Opaque(Vec<u8>),
}

/// A NITRO-framed file of a kind this crate has no full layout for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FramedFile {
    pub header: StoredHeader,
    /// Bytes between the 16-byte header and `headerSize`.
    pub header_extension: Vec<u8>,
    pub body: FramedBody,
    /// Bytes after `fileSize`.
    pub trailing: Vec<u8>,
}

impl FramedFile {
    /// Strict on the header: a 0xFEFF/0xFFFE byte-order mark, an ASCII signature,
    /// `16 <= headerSize <= fileSize <= len`.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < FILE_HEADER_SIZE {
            return Err(G2dError::Truncated {
                what: "file header",
                need: FILE_HEADER_SIZE,
                have: data.len(),
            });
        }
        let mut r = Rd::new(data, "file header");
        let signature = Signature(r.take(4)?.try_into().unwrap());
        let header = StoredHeader {
            signature,
            byte_order: r.u16()?,
            version: r.u16()?,
            file_size: r.u32()?,
            header_size: r.u16()?,
            data_blocks: r.u16()?,
        };
        if !matches!(header.byte_order, 0xFEFF | 0xFFFE) {
            return Err(field("byte order mark", header.byte_order as u64));
        }
        if !signature
            .0
            .iter()
            .all(|c| c.is_ascii_graphic() || *c == b' ')
        {
            return Err(G2dError::Signature(signature));
        }
        let (hs, fs) = (header.header_size as usize, header.file_size as usize);
        let cut = if fs > data.len() && (FILE_HEADER_SIZE..=data.len()).contains(&hs) {
            walk_cut(data, hs, header.data_blocks)
        } else {
            None
        };
        if hs < FILE_HEADER_SIZE || hs > fs || (fs > data.len() && cut.is_none()) {
            return Err(field(
                "headerSize/fileSize",
                ((hs as u64) << 32) | fs as u64,
            ));
        }
        let header_extension = data[FILE_HEADER_SIZE..hs].to_vec();
        if let Some(body) = cut {
            return Ok(Self {
                header,
                header_extension,
                body,
                trailing: Vec::new(),
            });
        }
        let trailing = data[fs..].to_vec();
        // Walk the blocks with nds-nitro when the byte order allows it.
        let mut body = FramedBody::Opaque(data[hs..fs].to_vec());
        if header.byte_order == 0xFEFF {
            if let Ok(f) = NitroFile::parse(data) {
                body = FramedBody::Blocks {
                    blocks: f
                        .blocks
                        .iter()
                        .map(|b| RawBlock {
                            kind: b.kind,
                            payload: b.payload.to_vec(),
                        })
                        .collect(),
                    slack: f.slack().to_vec(),
                };
            }
        } else if let Some(blocks) = walk_any(&data[..fs], hs, header.data_blocks) {
            body = blocks;
        }
        Ok(Self {
            header,
            header_extension,
            body,
            trailing,
        })
    }

    /// Write back with the stored header fields.
    pub fn to_bytes(&self) -> Vec<u8> {
        let h = &self.header;
        let mut o = Vec::new();
        o.extend_from_slice(&h.signature.0);
        o.extend_from_slice(&h.byte_order.to_le_bytes());
        o.extend_from_slice(&h.version.to_le_bytes());
        o.extend_from_slice(&h.file_size.to_le_bytes());
        o.extend_from_slice(&h.header_size.to_le_bytes());
        o.extend_from_slice(&h.data_blocks.to_le_bytes());
        o.extend_from_slice(&self.header_extension);
        match &self.body {
            FramedBody::Blocks { blocks, slack } => {
                for b in blocks {
                    o.extend_from_slice(&b.kind.0);
                    o.extend_from_slice(
                        &((BLOCK_HEADER_SIZE + b.payload.len()) as u32).to_le_bytes(),
                    );
                    o.extend_from_slice(&b.payload);
                }
                o.extend_from_slice(slack);
            }
            FramedBody::Opaque(b) => o.extend_from_slice(b),
        }
        o.extend_from_slice(&self.trailing);
        o
    }

    /// True when the stored `fileSize` counts more bytes than the file holds (read with
    /// the cut-file rule; see the module notes).
    pub fn is_cut(&self) -> bool {
        self.header.file_size as usize > self.to_bytes().len()
    }

    /// The blocks, when they chain.
    pub fn blocks(&self) -> &[RawBlock] {
        match &self.body {
            FramedBody::Blocks { blocks, .. } => blocks,
            FramedBody::Opaque(_) => &[],
        }
    }

    /// The first block of `kind`.
    pub fn block(&self, kind: &[u8; 4]) -> Option<&RawBlock> {
        self.blocks().iter().find(|b| &b.kind.0 == kind)
    }

    /// A short JSON description: header fields and the block list.
    pub fn to_json(&self) -> serde_json::Value {
        let h = &self.header;
        let blocks: Vec<serde_json::Value> = self
            .blocks()
            .iter()
            .map(|b| {
                serde_json::json!({
                    "kind": String::from_utf8_lossy(&b.kind.0),
                    "size": b.payload.len() + BLOCK_HEADER_SIZE,
                })
            })
            .collect();
        serde_json::json!({
            "signature": String::from_utf8_lossy(&h.signature.0),
            "byte_order": format!("{:#06x}", h.byte_order),
            "version": format!("{:#06x}", h.version),
            "file_size": h.file_size,
            "header_size": h.header_size,
            "data_blocks": h.data_blocks,
            "blocks_chain": matches!(self.body, FramedBody::Blocks { .. }),
            "blocks": blocks,
            "trailing": self.trailing.len(),
        })
    }
}

/// Walk `(kind, size)` blocks without the byte-order check (for 0xFFFE files).
/// The blocks of a file whose `fileSize` exceeds the buffer (corpus-derived): whole
/// blocks from `hs` that end exactly at the buffer end, at most `n` of them (a copy cut
/// after a block, or a `fileSize` that counts bytes the file never had). The runtime
/// readers in our decompiles take the file length from the file system and find their
/// data from the start of the file; none reads `fileSize` or `dataBlocks`. The header
/// fields are kept as stored. `None` for anything else.
fn walk_cut(data: &[u8], hs: usize, n: u16) -> Option<FramedBody> {
    let (mut o, mut blocks) = (hs, Vec::new());
    while o < data.len() && blocks.len() < n as usize {
        let h = data.get(o..o + 8)?;
        let size = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
        if size < 8 || o + size > data.len() {
            return None;
        }
        blocks.push(RawBlock {
            kind: Signature([h[0], h[1], h[2], h[3]]),
            payload: data[o + 8..o + size].to_vec(),
        });
        o += size;
    }
    (o == data.len() && !blocks.is_empty()).then_some(FramedBody::Blocks {
        blocks,
        slack: Vec::new(),
    })
}

fn walk_any(data: &[u8], hs: usize, n: u16) -> Option<FramedBody> {
    let mut o = hs;
    let mut blocks = Vec::new();
    for _ in 0..n {
        let h = data.get(o..o + 8)?;
        let size = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
        if size < 8 || o + size > data.len() {
            return None;
        }
        blocks.push(RawBlock {
            kind: Signature([h[0], h[1], h[2], h[3]]),
            payload: data[o + 8..o + size].to_vec(),
        });
        o += size;
    }
    Some(FramedBody::Blocks {
        blocks,
        slack: data[o..].to_vec(),
    })
}

/// A corpus-derived `PALT` block of `NTPL`/`NTBG` (`u32 count`, colors, padding).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CountedPalette {
    pub colors: Vec<u16>,
    pub padding: Vec<u8>,
}

impl CountedPalette {
    pub fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "PALT");
        let n = r.count(2)?;
        let colors = (0..n).map(|_| r.u16()).collect::<Result<Vec<_>>>()?;
        let padding = r.rest().to_vec();
        if padding.len() >= 4 {
            return Err(field("PALT padding", padding.len() as u64));
        }
        Ok(Self { colors, padding })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = (self.colors.len() as u32).to_le_bytes().to_vec();
        for c in &self.colors {
            o.extend_from_slice(&c.to_le_bytes());
        }
        o.extend_from_slice(&self.padding);
        o
    }
}

/// Zero padding after `n` bytes to a multiple of 4.
fn pad4(n: usize) -> usize {
    (4 - n % 4) % 4
}

fn take_pad(r: &mut Rd, what: &'static str) -> Result<Vec<u8>> {
    let p = r.take(pad4(r.o))?.to_vec();
    if p.iter().any(|&b| b != 0) {
        return Err(field(what, p.len() as u64));
    }
    Ok(p)
}

/// An `NTBG` `BGDT` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BgData {
    /// 0 = 4bpp, 1 = 8bpp, 2 = 8bpp with extended palettes, 0x10 = 256-color bitmap.
    pub bpp_code: u8,
    /// BG screen size in the low 2 bits (0xFF in some files).
    pub screen_size: u8,
    /// 2 or 4 (0 for a bitmap).
    pub entry_bytes: u16,
    pub width: u16,
    pub height: u16,
    pub width2: u16,
    pub height2: u16,
    pub screen: Vec<u8>,
    /// Zero padding after the screen to a multiple of 4.
    pub screen_pad: Vec<u8>,
    pub chars: Vec<u8>,
}

impl BgData {
    pub fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "BGDT");
        let bpp_code = r.u8()?;
        let screen_size = r.u8()?;
        let entry_bytes = r.u16()?;
        let ok = match bpp_code {
            0..=2 => matches!(entry_bytes, 2 | 4),
            0x10 => entry_bytes == 0,
            _ => false,
        };
        if !ok {
            return Err(field(
                "BGDT mode",
                ((bpp_code as u64) << 16) | entry_bytes as u64,
            ));
        }
        let screen_bytes = r.u32()? as usize;
        let width = r.u16()?;
        let height = r.u16()?;
        let width2 = r.u16()?;
        let height2 = r.u16()?;
        let char_bytes = r.u32()? as usize;
        if screen_bytes != width as usize * height as usize * entry_bytes as usize {
            return Err(field("BGDT screen size", screen_bytes as u64));
        }
        let screen = r.take(screen_bytes)?.to_vec();
        let screen_pad = take_pad(&mut r, "BGDT screen padding")?;
        let chars = r.take(char_bytes)?.to_vec();
        r.end()?;
        if bpp_code == 0x10 && chars.len() != width as usize * height as usize * 64 {
            return Err(field("BGDT bitmap size", chars.len() as u64));
        }
        Ok(Self {
            bpp_code,
            screen_size,
            entry_bytes,
            width,
            height,
            width2,
            height2,
            screen,
            screen_pad,
            chars,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = vec![self.bpp_code, self.screen_size];
        o.extend_from_slice(&self.entry_bytes.to_le_bytes());
        o.extend_from_slice(&(self.screen.len() as u32).to_le_bytes());
        for v in [self.width, self.height, self.width2, self.height2] {
            o.extend_from_slice(&v.to_le_bytes());
        }
        o.extend_from_slice(&(self.chars.len() as u32).to_le_bytes());
        o.extend_from_slice(&self.screen);
        o.extend_from_slice(&self.screen_pad);
        o.extend_from_slice(&self.chars);
        o
    }

    pub fn is_bitmap(&self) -> bool {
        self.bpp_code == 0x10
    }

    pub fn bpp(&self) -> nds_g2d::Bpp {
        if self.bpp_code == 0 {
            nds_g2d::Bpp::Four
        } else {
            nds_g2d::Bpp::Eight
        }
    }

    /// Entries in row-major order: (character name, h flip, v flip, palette).
    pub fn entries(&self) -> Vec<(u32, bool, bool, u8)> {
        if self.entry_bytes == 2 {
            self.screen
                .chunks_exact(2)
                .map(|c| {
                    let e = ScreenEntry::from_u16(u16::from_le_bytes([c[0], c[1]]));
                    (e.char_name as u32, e.h_flip, e.v_flip, e.palette)
                })
                .collect()
        } else {
            self.screen
                .chunks_exact(4)
                .map(|c| {
                    let v = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                    (
                        v & 0xFFFF,
                        v & (1 << 26) != 0,
                        v & (1 << 27) != 0,
                        (v >> 28) as u8,
                    )
                })
                .collect()
        }
    }
}

/// OBJ sizes by the `OBJD` shape index (shape 0–2 × size 0–3 as the reader's table
/// lists them).
pub const OBJ_SIZES: [(u16, u16); 12] = [
    (8, 8),
    (16, 16),
    (32, 32),
    (64, 64),
    (16, 8),
    (32, 8),
    (32, 16),
    (64, 32),
    (8, 16),
    (8, 32),
    (16, 32),
    (32, 64),
];

/// An `NTBG` `OBJD` block: a grid of OBJ cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjData {
    /// 0x20 = 4bpp, 0x21 = 8bpp, 0x30 = bitmap OBJ (BGR555, bit 15 alpha).
    pub format: u8,
    /// 0x80 | index into [`OBJ_SIZES`].
    pub shape: u8,
    pub field_a: u16,
    pub cols: u16,
    pub rows: u16,
    pub field_14: u32,
    pub cols2: u16,
    pub rows2: u16,
    /// Per cell: first character (32-byte units) in bits 0–15, palette in bits 28–31.
    pub cells: Vec<u32>,
    pub table_pad: Vec<u8>,
    pub chars: Vec<u8>,
}

impl ObjData {
    pub fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "OBJD");
        let format = r.u8()?;
        let shape = r.u8()?;
        let field_a = r.u16()?;
        let table_bytes = r.u32()? as usize;
        let cols = r.u16()?;
        let rows = r.u16()?;
        let field_14 = r.u32()?;
        let cols2 = r.u16()?;
        let rows2 = r.u16()?;
        let char_bytes = r.u32()? as usize;
        if !matches!(format, 0x20 | 0x21 | 0x30) {
            return Err(field("OBJD format", format as u64));
        }
        if (shape & 0x0F) as usize >= OBJ_SIZES.len() {
            return Err(field("OBJD shape", shape as u64));
        }
        if table_bytes != 4 * cols as usize * rows as usize {
            return Err(field("OBJD table size", table_bytes as u64));
        }
        let cells = (0..table_bytes / 4)
            .map(|_| r.u32())
            .collect::<Result<Vec<_>>>()?;
        let table_pad = take_pad(&mut r, "OBJD table padding")?;
        let chars = r.take(char_bytes)?.to_vec();
        r.end()?;
        Ok(Self {
            format,
            shape,
            field_a,
            cols,
            rows,
            field_14,
            cols2,
            rows2,
            cells,
            table_pad,
            chars,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = vec![self.format, self.shape];
        o.extend_from_slice(&self.field_a.to_le_bytes());
        o.extend_from_slice(&(4 * self.cells.len() as u32).to_le_bytes());
        o.extend_from_slice(&self.cols.to_le_bytes());
        o.extend_from_slice(&self.rows.to_le_bytes());
        o.extend_from_slice(&self.field_14.to_le_bytes());
        o.extend_from_slice(&self.cols2.to_le_bytes());
        o.extend_from_slice(&self.rows2.to_le_bytes());
        o.extend_from_slice(&(self.chars.len() as u32).to_le_bytes());
        for c in &self.cells {
            o.extend_from_slice(&c.to_le_bytes());
        }
        o.extend_from_slice(&self.table_pad);
        o.extend_from_slice(&self.chars);
        o
    }

    /// Cell size in pixels.
    pub fn cell_size(&self) -> (u16, u16) {
        OBJ_SIZES[(self.shape & 0x0F) as usize]
    }
}

/// An `NTBG` `DFPL` block: one byte per tile, kept as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TilePalettes {
    pub values: Vec<u8>,
    pub pad: Vec<u8>,
}

impl TilePalettes {
    pub fn parse(p: &[u8]) -> Result<Self> {
        let mut r = Rd::new(p, "DFPL");
        let n = r.u32()? as usize;
        let values = r.take(n)?.to_vec();
        let pad = take_pad(&mut r, "DFPL padding")?;
        r.end()?;
        Ok(Self { values, pad })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = (self.values.len() as u32).to_le_bytes().to_vec();
        o.extend_from_slice(&self.values);
        o.extend_from_slice(&self.pad);
        o
    }
}
