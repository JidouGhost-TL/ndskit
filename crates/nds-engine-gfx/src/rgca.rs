//! `RGCA` (`.acgr`): a character file with the NITRO file header and one `CHAR` block.
//!
//! Typed from the retail loaders: the file (optionally SDK-compressed as a whole) is
//! handed to the SDK block finder, which starts at `headerSize`, walks `dataBlocks`
//! blocks by their sizes and returns the `CHAR` block; the loader then adds the block
//! payload address to `pRawData`. The upload compares the mapping type: 1D mappings
//! copy `szByte` bytes straight from the data (so `W`/`H` are not used), 2D copies `H`
//! rows of `W` characters into a 32-character-wide destination. No code checks the file
//! signature or version.
//!
//! ```text
//! 'RGCA' u16 0xFEFF u16 version u32 fileSize u16 headerSize(16) u16 dataBlocks(1)
//! 'RAHC' u32 blockSize (= 8 + 24 + szByte)
//!   u16 H, u16 W        characters (under 1D mapping a nominal 1 KB-per-row shape)
//!   u32 pixelFmt        3 = 4bpp, 4 = 8bpp
//!   u32 mappingType     0 (2D), 0x10/0x100010/0x200010/0x300010 (1D)
//!   u32 characterFmt, u32 szByte, u32 pRawData (0x18), szByte bytes of 8x8 characters
//! ```
//!
//! The payload is the SDK `NNSG2dCharacterData`, so [`Rgca::characters`] hands it to the
//! NITRO renderers unchanged. Bytes after `fileSize` are kept; a file whose data ends
//! before `szByte` (cut short by its compressed container) is read by
//! [`Rgca::parse_lenient`] only.
#[allow(unused_imports)]
use crate::prelude::*;

use nds_g2d::{Bpp, CharacterData, Mapping, TexFmt};

use crate::error::{field, Error, Result};
use crate::rd::Rd;

pub const MAGIC: &[u8; 4] = b"RGCA";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgca {
    pub byte_order: u16,
    pub version: u16,
    /// `fileSize` as stored.
    pub file_size: u32,
    pub header_size: u16,
    pub data_blocks: u16,
    /// `blockSize` as stored.
    pub block_size: u32,
    pub height: u16,
    pub width: u16,
    pub pixel_format: u32,
    pub mapping: u32,
    pub character_format: u32,
    /// `szByte` as stored.
    pub size_bytes: u32,
    pub data_offset: u32,
    /// Character data (shorter than `szByte` only in a cut file).
    pub data: Vec<u8>,
    /// Bytes after `fileSize`.
    pub trailing: Vec<u8>,
}

impl Rgca {
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::read(data, false)
    }

    /// Also accepts character data that ends before `szByte` at the end of the input.
    pub fn parse_lenient(data: &[u8]) -> Result<Self> {
        Self::read(data, true)
    }

    /// Whether the character data is shorter than `szByte`.
    pub fn is_cut(&self) -> bool {
        self.data.len() < self.size_bytes as usize
    }

    fn read(d: &[u8], lenient: bool) -> Result<Self> {
        let mut r = Rd::new(d, "RGCA header");
        if &r.tag()? != MAGIC {
            return Err(Error::BadMagic);
        }
        let byte_order = r.u16()?;
        let version = r.u16()?;
        let file_size = r.u32()?;
        let header_size = r.u16()?;
        let data_blocks = r.u16()?;
        if byte_order != 0xFEFF {
            return Err(field("byte order mark", byte_order));
        }
        if header_size != 16 || data_blocks != 1 {
            return Err(field(
                "headerSize/dataBlocks",
                (header_size as u32) << 16 | data_blocks as u32,
            ));
        }
        if &r.tag()? != b"RAHC" {
            return Err(field("block kind", 0u32));
        }
        let block_size = r.u32()?;
        let height = r.u16()?;
        let width = r.u16()?;
        let pixel_format = r.u32()?;
        let mapping = r.u32()?;
        let character_format = r.u32()?;
        let size_bytes = r.u32()?;
        let data_offset = r.u32()?;
        if !matches!(pixel_format, 3 | 4) {
            return Err(field("pixelFmt", pixel_format));
        }
        if Mapping::from_u32(mapping).is_none() {
            return Err(field("mappingType", mapping));
        }
        if character_format != 0 || data_offset != 0x18 {
            return Err(field("characterFmt/pRawData", character_format as u64));
        }
        let char_bytes = if pixel_format == 3 { 32 } else { 64 };
        if size_bytes % char_bytes != 0 {
            return Err(field("szByte", size_bytes));
        }
        if block_size != 32 + size_bytes || file_size != 16 + block_size {
            return Err(field("blockSize/fileSize", block_size));
        }
        let fs = file_size as usize;
        let (data, trailing) = if fs <= d.len() {
            let body = r.take(size_bytes as usize)?.to_vec();
            (body, d[fs..].to_vec())
        } else if lenient {
            (r.rest().to_vec(), Vec::new())
        } else {
            return Err(Error::Truncated {
                what: "RGCA characters",
                need: fs,
                have: d.len(),
            });
        };
        if mapping == 0 && width as u32 * height as u32 * char_bytes != size_bytes {
            return Err(field("2D W*H", width as u32 * height as u32));
        }
        Ok(Self {
            byte_order,
            version,
            file_size,
            header_size,
            data_blocks,
            block_size,
            height,
            width,
            pixel_format,
            mapping,
            character_format,
            size_bytes,
            data_offset,
            data,
            trailing,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = MAGIC.to_vec();
        o.extend_from_slice(&self.byte_order.to_le_bytes());
        o.extend_from_slice(&self.version.to_le_bytes());
        o.extend_from_slice(&self.file_size.to_le_bytes());
        o.extend_from_slice(&self.header_size.to_le_bytes());
        o.extend_from_slice(&self.data_blocks.to_le_bytes());
        o.extend_from_slice(b"RAHC");
        o.extend_from_slice(&self.block_size.to_le_bytes());
        o.extend_from_slice(&self.height.to_le_bytes());
        o.extend_from_slice(&self.width.to_le_bytes());
        for v in [
            self.pixel_format,
            self.mapping,
            self.character_format,
            self.size_bytes,
            self.data_offset,
        ] {
            o.extend_from_slice(&v.to_le_bytes());
        }
        o.extend_from_slice(&self.data);
        o.extend_from_slice(&self.trailing);
        o
    }

    pub fn bpp(&self) -> Bpp {
        if self.pixel_format == 3 {
            Bpp::Four
        } else {
            Bpp::Eight
        }
    }

    pub fn mapping(&self) -> Mapping {
        Mapping::from_u32(self.mapping).expect("checked at parse")
    }

    /// The character data as the NITRO renderers take it. Under 1D mapping the shape
    /// fields are set to the SDK's 0xFFFF, as the upload ignores them; whole characters
    /// only.
    pub fn characters(&self) -> CharacterData {
        let cb = self.bpp().char_bytes();
        let data = self.data[..self.data.len() / cb * cb].to_vec();
        let one_d = self.mapping != 0;
        CharacterData {
            height: if one_d { 0xFFFF } else { self.height },
            width: if one_d { 0xFFFF } else { self.width },
            pixel_format: TexFmt::from_u32(self.pixel_format),
            mapping: self.mapping(),
            character_format: self.character_format,
            size_bytes: data.len() as u32,
            data_offset: 0x18,
            gap: Vec::new(),
            data,
            tail: Vec::new(),
        }
    }
}
