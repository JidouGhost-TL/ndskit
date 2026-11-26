//! `SE3B` scene files.
//!
//! A NITRO-style header, then a chain of blocks to the end of the file:
//!
//! | offset | field |
//! |--------|-------|
//! | 0x00 | `SE3B` |
//! | 0x04 | `u16` byte-order mark 0xFEFF |
//! | 0x06 | `u16` version |
//! | 0x08 | `u32` file size |
//! | 0x0C | `u16` header size (0x14) |
//! | 0x0E | `u16` block count |
//! | 0x10 | `u32` file offset of the root block (the one of kind 0) |
//!
//! Each block is `u32 kind`, `u32 size` (including these 8 bytes), then its payload.
//! Payload words that hold file offsets point at other blocks. **The block layer and the
//! header fields are read from the files themselves (every file chains exactly to its
//! end, the count matches, and the root offset lands on its only kind-0 block); the
//! payload of each kind is kept as bytes.**
#[allow(unused_imports)]
use crate::prelude::*;
use crate::{Error, Result};

pub const SIGNATURE: [u8; 4] = *b"SE3B";
pub const HEADER_SIZE: usize = 0x14;
const BOM: u16 = 0xFEFF;

/// One block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: u32,
    pub payload: Vec<u8>,
}

/// A parsed scene file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scene {
    pub version: u16,
    pub blocks: Vec<Block>,
    /// Index into `blocks` of the root block.
    pub root: usize,
}

fn rd16(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}
fn rd32(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}

impl Scene {
    pub fn parse(d: &[u8]) -> Result<Self> {
        if d.len() < HEADER_SIZE {
            return Err(Error::Truncated {
                what: "SE3B header",
                offset: 0,
                need: HEADER_SIZE,
            });
        }
        if d[..4] != SIGNATURE {
            return Err(Error::Signature(d[..4].try_into().unwrap()));
        }
        let inv = |what, offset, value: u64| Error::Invalid {
            what,
            offset,
            value,
        };
        let bom = rd16(d, 4);
        if bom != BOM {
            return Err(inv("SE3B byte-order mark", 4, bom as u64));
        }
        let version = rd16(d, 6);
        let size = rd32(d, 8) as usize;
        if size != d.len() {
            return Err(inv("SE3B file size", 8, size as u64));
        }
        let hs = rd16(d, 0xc) as usize;
        if hs != HEADER_SIZE {
            return Err(inv("SE3B header size", 0xc, hs as u64));
        }
        let count = rd16(d, 0xe) as usize;
        let root_off = rd32(d, 0x10) as usize;
        let mut blocks = Vec::new();
        let mut root = None;
        let mut o = HEADER_SIZE;
        while o < d.len() {
            if o + 8 > d.len() {
                return Err(Error::Truncated {
                    what: "SE3B block header",
                    offset: o,
                    need: 8,
                });
            }
            let kind = rd32(d, o);
            let n = rd32(d, o + 4) as usize;
            if n < 8 || n > d.len() - o {
                return Err(inv("SE3B block size", o + 4, n as u64));
            }
            if o == root_off {
                root = Some(blocks.len());
            }
            blocks.push(Block {
                kind,
                payload: d[o + 8..o + n].to_vec(),
            });
            o += n;
        }
        if blocks.len() != count {
            return Err(inv("SE3B block count", 0xe, count as u64));
        }
        let root = root.ok_or(inv("SE3B root offset", 0x10, root_off as u64))?;
        Ok(Self {
            version,
            blocks,
            root,
        })
    }

    /// File offset of each block.
    pub fn offsets(&self) -> Vec<usize> {
        let mut o = HEADER_SIZE;
        self.blocks
            .iter()
            .map(|b| {
                let at = o;
                o += 8 + b.payload.len();
                at
            })
            .collect()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let offs = self.offsets();
        let size = HEADER_SIZE
            + self
                .blocks
                .iter()
                .map(|b| 8 + b.payload.len())
                .sum::<usize>();
        let mut out = Vec::with_capacity(size);
        out.extend_from_slice(&SIGNATURE);
        out.extend_from_slice(&BOM.to_le_bytes());
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&(size as u32).to_le_bytes());
        out.extend_from_slice(&(HEADER_SIZE as u16).to_le_bytes());
        out.extend_from_slice(&(self.blocks.len() as u16).to_le_bytes());
        out.extend_from_slice(&(offs.get(self.root).copied().unwrap_or(0) as u32).to_le_bytes());
        for b in &self.blocks {
            out.extend_from_slice(&b.kind.to_le_bytes());
            out.extend_from_slice(&((8 + b.payload.len()) as u32).to_le_bytes());
            out.extend_from_slice(&b.payload);
        }
        out
    }

    /// NUL-terminated printable runs of at least four bytes in each block's payload, as
    /// `(block, payload offset, text)`.
    pub fn strings(&self) -> Vec<(usize, usize, String)> {
        let mut out = Vec::new();
        for (bi, b) in self.blocks.iter().enumerate() {
            let p = &b.payload;
            let mut i = 0;
            while i < p.len() {
                let s = i;
                while i < p.len() && (p[i] >= 0x20 || p[i] == b'\n' || p[i] == b'\t') {
                    i += 1;
                }
                if i - s >= 4 && i < p.len() && p[i] == 0 {
                    out.push((bi, s, String::from_utf8_lossy(&p[s..i]).into_owned()));
                }
                i += 1;
            }
        }
        out
    }
}
