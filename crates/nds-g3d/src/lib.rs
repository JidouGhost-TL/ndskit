//! NITRO-System G3D model and texture files: `.nsbmd` (`BMD0`) and `.nsbtx` (`BTX0`).
//!
//! Sources (official only): NITRO-System `G3D_BinaryFormat.pdf` (§3.1, §3.2),
//! `G3D_Overview.pdf`, `g3dcvtr_UsersManual.pdf`, the NITRO Programming Manual (geometry
//! commands §6.2, texture formats §6.3.5.2), `NITRO_4x4tex_manual`, the Intermediate File
//! Format manual (envelope vertex spaces), and the headers `nnsys/g3d/binres/res_struct.h`,
//! `nnsys/g3d/sbc.h` and NitroSDK `nitro/gx/*.h`, `nitro/hw/ARM9/ioreg_G3.h`.
//!
//! * [`dict`] — the shared patricia-tree resource dictionary (`NNSG3dResDict`).
//! * [`model`] — the `MDL0` block: model info, nodes, SBC, materials, shapes, envelope
//!   matrices.
//! * [`sbc`] — Structure Byte Code decode/encode.
//! * [`gx`] — geometry-engine display lists (packed command words) decode/encode.
//! * [`tex`] — the `TEX0` block and every texture format, decoded to RGBA.
//! * [`scene`] — runs the SBC and display lists to produce bind-pose geometry.
//! * [`gltf`] — glTF 2.0 export.
//!
//! Every parser is strict and every writer reproduces the input bytes exactly; bytes the
//! format does not describe (alignment padding) are kept in the model as `pad`/`gap` fields.
//!
//! File framing: G3D files use the common NITRO-System 16-byte header followed by a table
//! of `dataBlocks` block offsets (`u32 offset[dataBlocks]`, G3D_BinaryFormat §3.1.1).
//! `headerSize` is 16, so the table sits outside the declared header; it is read with
//! [`nds_nitro::ParseOptions::offset_table`] and written with
//! [`nds_nitro::write_offset_table_file`].
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(all(test, not(feature = "std")))]
extern crate std;

/// `alloc` names the `std` prelude would otherwise provide.
#[allow(unused_imports)]
mod prelude {
    #[cfg(not(feature = "std"))]
    pub(crate) use crate::float::FloatExt;
    pub(crate) use alloc::borrow::ToOwned;
    pub(crate) use alloc::boxed::Box;
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
}
#[allow(unused_imports)]
use prelude::*;

mod float;

pub mod catalog;
pub mod dict;
pub mod gltf;
pub mod gx;
pub mod model;
pub mod sbc;
pub mod scene;
pub mod tex;

use core::fmt;

pub use dict::{DictEntry, ResDict, ResName, TreeNode};
pub use model::{Model, ModelSet};
pub use nds_nitro::{FileHeader, NitroError, Signature};
use nds_nitro::{NitroFile, ParseOptions};
pub use tex::TexSet;

/// Errors from parsing G3D data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Common NITRO framing error.
    Nitro(NitroError),
    /// A read past the end of the available bytes.
    Truncated {
        what: &'static str,
        offset: usize,
        need: usize,
        have: usize,
    },
    /// A field holds a value the format does not allow.
    Invalid {
        what: &'static str,
        offset: usize,
        value: u64,
    },
}

impl Error {
    pub(crate) fn invalid(what: &'static str, offset: usize, value: u64) -> Self {
        Self::Invalid {
            what,
            offset,
            value,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nitro(e) => write!(f, "{e}"),
            Self::Truncated {
                what,
                offset,
                need,
                have,
            } => write!(f, "{what} at {offset:#x}: need {need} bytes, have {have}"),
            Self::Invalid {
                what,
                offset,
                value,
            } => write!(f, "{what} at {offset:#x}: invalid value {value:#x}"),
        }
    }
}

impl core::error::Error for Error {}

impl From<NitroError> for Error {
    fn from(e: NitroError) -> Self {
        Self::Nitro(e)
    }
}

pub type Result<T> = core::result::Result<T, Error>;

/// Bounds-checked little-endian reads over a byte slice.
#[derive(Clone, Copy)]
pub(crate) struct Reader<'a> {
    pub b: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        Self { b }
    }
    pub fn bytes(&self, o: usize, n: usize) -> Result<&'a [u8]> {
        o.checked_add(n)
            .and_then(|e| self.b.get(o..e))
            .ok_or(Error::Truncated {
                what: "data",
                offset: o,
                need: n,
                have: self.b.len().saturating_sub(o),
            })
    }
    pub fn u8(&self, o: usize) -> Result<u8> {
        Ok(self.bytes(o, 1)?[0])
    }
    pub fn u16(&self, o: usize) -> Result<u16> {
        let b = self.bytes(o, 2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    pub fn u32(&self, o: usize) -> Result<u32> {
        let b = self.bytes(o, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn i16(&self, o: usize) -> Result<i16> {
        Ok(self.u16(o)? as i16)
    }
    pub fn i32(&self, o: usize) -> Result<i32> {
        Ok(self.u32(o)? as i32)
    }
}

pub(crate) fn put16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}
pub(crate) fn put32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// `fx32` (signed 20.12) to float.
pub fn fx32(v: i32) -> f64 {
    v as f64 / 4096.0
}

/// `fx16` (signed 4.12) to float.
pub fn fx16(v: i16) -> f64 {
    v as f64 / 4096.0
}

/// Signature of a model file (stored in reading order).
pub const SIG_BMD0: [u8; 4] = *b"BMD0";
/// Signature of a texture file.
pub const SIG_BTX0: [u8; 4] = *b"BTX0";
/// Model block kind.
pub const BLK_MDL0: [u8; 4] = *b"MDL0";
/// Texture/palette block kind.
pub const BLK_TEX0: [u8; 4] = *b"TEX0";
/// An application block appended after the G3D blocks of a model file (corpus-derived).
/// The runtime's model and texture lookups ignore it; the application that ships it
/// reads the file header, takes the last entry of the block offset table and checks that
/// block's kind against this tag before reading it. Kept as bytes.
pub const BLK_VCL0: [u8; 4] = *b"VCL0";

/// One data block of a G3D file.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum G3dBlock {
    Models(ModelSet),
    Textures(TexSet),
    /// A trailing application block ([`BLK_VCL0`]), header included, kept verbatim.
    App(Vec<u8>),
}

/// A parsed `.nsbmd` or `.nsbtx` file.
#[derive(Debug, Clone, PartialEq)]
pub struct G3dFile {
    /// The 16-byte header; `file_size` and `data_blocks` are recomputed on write.
    pub header: FileHeader,
    pub blocks: Vec<G3dBlock>,
    /// Bytes before each block (after the offset table or the previous block), kept for
    /// exact writes; normally empty.
    pub gaps: Vec<Vec<u8>>,
    /// Bytes after the last block and before `fileSize`.
    pub slack: Vec<u8>,
    /// Bytes after `fileSize` in the input buffer (container alignment), kept so a write
    /// reproduces the whole buffer.
    pub trailing: Vec<u8>,
}

impl G3dFile {
    /// Parse a `BMD0` or `BTX0` file.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let header = nds_nitro::read_header(data)?;
        let sig = header.signature;
        if !(sig.0 == SIG_BMD0 || sig.0 == SIG_BTX0) {
            return Err(NitroError::UnexpectedSignature {
                expected: SIG_BMD0,
                found: sig,
            }
            .into());
        }
        if header.header_size as usize != nds_nitro::FILE_HEADER_SIZE {
            return Err(NitroError::HeaderSize(header.header_size).into());
        }
        let n = header.data_blocks as usize;
        // A model file may carry one trailing application block after its G3D blocks.
        let max_blocks = if sig.0 == SIG_BMD0 { 3 } else { 1 };
        if n == 0 || n > max_blocks {
            return Err(Error::invalid("dataBlocks", 14, n as u64));
        }
        let file = NitroFile::parse_with(data, &ParseOptions::offset_table())?;
        let mut blocks = Vec::new();
        let mut gaps = Vec::new();
        let mut pool_sized = false;
        for (i, b) in file.blocks.iter().enumerate() {
            if !b.offset.is_multiple_of(4) {
                return Err(Error::invalid("block offset", 16 + 4 * i, b.offset as u64));
            }
            gaps.push(file.gap_before(i).to_vec());
            let kind = b.kind.as_stored();
            let blk = b.bytes(&file);
            let block = if kind == BLK_VCL0 && sig.0 == SIG_BMD0 && i > 0 && i + 1 == n {
                G3dBlock::App(blk.to_vec())
            } else if kind == BLK_MDL0 && sig.0 == SIG_BMD0 && i == 0 {
                G3dBlock::Models(match ModelSet::parse(blk) {
                    // Version 1 files may use the earlier model header layout.
                    Err(e) if header.version == 1 => {
                        ModelSet::parse_layout(blk, model::ModelLayout::Version1).map_err(|_| e)?
                    }
                    r => r?,
                })
            } else if kind == BLK_TEX0 && (sig.0 == SIG_BTX0 || i == 1) && i < 2 {
                let last = i + 1 == file.blocks.len() && !file.slack().is_empty();
                let whole = &file.bytes[b.offset..];
                let documented = TexSet::parse(blk);
                // A last block whose size is the file offset of its texel pool runs to the
                // file end; read that way first when the documented reading fails or has
                // to cut the last pool short.
                let texel_sized =
                    if last && documented.as_ref().map_or(true, |t| t.short_pool.is_some()) {
                        TexSet::parse_texel_sized(whole, b.offset as u32).ok()
                    } else {
                        None
                    };
                G3dBlock::Textures(match (documented, texel_sized) {
                    (_, Some(t)) => {
                        pool_sized = true;
                        t
                    }
                    // So does a last block whose size counts only its pools.
                    (Err(e), None) if last => {
                        let t = TexSet::parse_pool_sized(whole).map_err(|_| e)?;
                        pool_sized = true;
                        t
                    }
                    (r, None) => r?,
                })
            } else {
                return Err(Error::invalid(
                    "block kind",
                    b.offset,
                    u32::from_le_bytes(kind) as u64,
                ));
            };
            blocks.push(block);
        }
        Ok(Self {
            header,
            blocks,
            gaps,
            slack: if pool_sized {
                Vec::new()
            } else {
                file.slack().to_vec()
            },
            trailing: file.trailing.to_vec(),
        })
    }

    /// Write the file (plus [`G3dFile::trailing`]).
    pub fn write(&self) -> Vec<u8> {
        let bodies: Vec<Vec<u8>> = self
            .blocks
            .iter()
            .map(|b| {
                let mut body = Vec::new();
                match b {
                    G3dBlock::Models(m) => m.write(&mut body),
                    G3dBlock::Textures(t) => t.write(&mut body),
                    G3dBlock::App(b) => body.extend_from_slice(b),
                }
                body
            })
            .collect();
        let parts: Vec<(&[u8], &[u8])> = bodies
            .iter()
            .enumerate()
            .map(|(i, b)| (self.gaps.get(i).map_or(&[][..], |g| &g[..]), &b[..]))
            .collect();
        let mut out = nds_nitro::write_offset_table_file(self.header, &parts, &self.slack);
        out.extend_from_slice(&self.trailing);
        out
    }

    /// The model block, if any.
    pub fn models(&self) -> Option<&ModelSet> {
        self.blocks.iter().find_map(|b| match b {
            G3dBlock::Models(m) => Some(m),
            _ => None,
        })
    }

    /// The texture block, if any.
    pub fn textures(&self) -> Option<&TexSet> {
        self.blocks.iter().find_map(|b| match b {
            G3dBlock::Textures(t) => Some(t),
            _ => None,
        })
    }
}
