//! Framing shared by every file in this crate: the 16-byte NITRO binary file header and
//! the `(BlockType, BlockSize)` block list, kept exact for byte-identical writes.
//!
//! NITRO-CHARACTER data files use the same header and block header as the runtime
//! formats (NITRO-CHARACTER Data File Format Specifications 1.0.6/1.0.7, §3.2 Table 3-1
//! and §3.3 Table 3-2), so [`nds_nitro`] parses them. Unlike the runtime formats they
//! store `FormatID` and `BlockType` in reading order (`NCCG`, `CHAR`), and the
//! `ByteOrderMark` bytes `FF FE` (0xFEFF read little-endian).
#[allow(unused_imports)]
use crate::prelude::*;

use nds_g2d::{G2dError, RawBlock, Result};
use nds_nitro::{NitroFile, Signature, BLOCK_HEADER_SIZE, FILE_HEADER_SIZE};

/// The framing of a block-structured NITRO file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// `FormatID` as stored.
    pub signature: Signature,
    /// `ByteOrderMark` as stored (0xFEFF for every file this crate parses).
    pub byte_order: u16,
    /// `FormatVersion`: major in the high byte, minor in the low byte.
    pub version: u16,
    /// Bytes between the 16-byte header and `HeaderSize` (empty for NITRO-CHARACTER).
    pub header_extension: Vec<u8>,
    /// Bytes after the last block inside `FileSize` (empty for NITRO-CHARACTER).
    pub slack: Vec<u8>,
    /// Bytes after `FileSize` in the buffer.
    pub trailing: Vec<u8>,
    /// `FileSize` as stored, when it counts bytes the buffer does not have (a file cut
    /// after its last stored block; [`parse_blocks_cut`]). `None` normally.
    pub declared_file_size: Option<u32>,
    /// Blocks `BlockCount` declares that are not stored (cut files only; normally 0).
    pub missing_blocks: u16,
}

impl Frame {
    /// A plain frame: 16-byte header, nothing after the blocks.
    pub fn new(signature: [u8; 4], version: u16) -> Self {
        Self {
            signature: Signature(signature),
            byte_order: nds_nitro::BYTE_ORDER_LITTLE,
            version,
            header_extension: Vec::new(),
            slack: Vec::new(),
            trailing: Vec::new(),
            declared_file_size: None,
            missing_blocks: 0,
        }
    }
}

/// Parse a block-structured file into its frame and raw blocks.
pub fn parse_blocks(data: &[u8]) -> Result<(Frame, Vec<RawBlock>)> {
    let f = NitroFile::parse(data)?;
    let frame = Frame {
        signature: f.header.signature,
        byte_order: f.header.byte_order,
        version: f.header.version,
        header_extension: f.header_extension().to_vec(),
        slack: f.slack().to_vec(),
        trailing: f.trailing.to_vec(),
        declared_file_size: None,
        missing_blocks: 0,
    };
    let blocks = f
        .blocks
        .iter()
        .map(|b| RawBlock {
            kind: b.kind,
            payload: b.payload.to_vec(),
        })
        .collect();
    Ok((frame, blocks))
}

/// [`parse_blocks`] for a file cut after its last stored block (corpus-derived):
/// `FileSize` exceeds the buffer and `BlockCount` declares more blocks than are stored,
/// while the stored blocks are whole and end exactly at the buffer end. The declared
/// `FileSize` and the absent block count are kept in the [`Frame`] and written back.
/// Fails (with [`parse_blocks`]'s error) for anything else.
pub fn parse_blocks_cut(data: &[u8]) -> Result<(Frame, Vec<RawBlock>)> {
    let first = match parse_blocks(data) {
        Ok(r) => return Ok(r),
        Err(e) => e,
    };
    let fail = || Err(first.clone());
    if data.len() < FILE_HEADER_SIZE {
        return fail();
    }
    let declared = u32::from_le_bytes(data[8..12].try_into().unwrap());
    let hs = u16::from_le_bytes([data[12], data[13]]) as usize;
    let n = u16::from_le_bytes([data[14], data[15]]) as usize;
    if declared as usize <= data.len() || hs < FILE_HEADER_SIZE || hs > data.len() {
        return fail();
    }
    let (mut off, mut k) = (hs, 0);
    while off < data.len() && k < n {
        if off + BLOCK_HEADER_SIZE > data.len() {
            return fail();
        }
        let size = u32::from_le_bytes(data[off + 4..off + 8].try_into().unwrap()) as usize;
        if size < BLOCK_HEADER_SIZE || off + size > data.len() {
            return fail();
        }
        off += size;
        k += 1;
    }
    if off != data.len() || k == 0 || k >= n {
        return fail();
    }
    let mut patched = data.to_vec();
    patched[8..12].copy_from_slice(&(data.len() as u32).to_le_bytes());
    patched[14..16].copy_from_slice(&(k as u16).to_le_bytes());
    let (mut frame, blocks) = parse_blocks(&patched).map_err(|_| first)?;
    frame.declared_file_size = Some(declared);
    frame.missing_blocks = (n - k) as u16;
    Ok((frame, blocks))
}

/// Write a frame around `(kind, payload)` blocks with recomputed sizes.
pub fn write_blocks(frame: &Frame, blocks: &[(Signature, Vec<u8>)]) -> Vec<u8> {
    let header_size = FILE_HEADER_SIZE + frame.header_extension.len();
    let body: usize = blocks
        .iter()
        .map(|(_, p)| BLOCK_HEADER_SIZE + p.len())
        .sum();
    let file_size = frame
        .declared_file_size
        .map_or(header_size + body + frame.slack.len(), |v| v as usize);
    let mut out = Vec::with_capacity(file_size + frame.trailing.len());
    out.extend_from_slice(&frame.signature.0);
    out.extend_from_slice(&frame.byte_order.to_le_bytes());
    out.extend_from_slice(&frame.version.to_le_bytes());
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&(header_size as u16).to_le_bytes());
    out.extend_from_slice(&(blocks.len() as u16 + frame.missing_blocks).to_le_bytes());
    out.extend_from_slice(&frame.header_extension);
    for (kind, payload) in blocks {
        out.extend_from_slice(&kind.0);
        out.extend_from_slice(&((BLOCK_HEADER_SIZE + payload.len()) as u32).to_le_bytes());
        out.extend_from_slice(payload);
    }
    out.extend_from_slice(&frame.slack);
    out.extend_from_slice(&frame.trailing);
    out
}

/// A little-endian reader over a block payload with bounds-checked reads.
pub(crate) struct Rd<'a> {
    pub b: &'a [u8],
    pub o: usize,
    what: &'static str,
}

impl<'a> Rd<'a> {
    pub fn new(b: &'a [u8], what: &'static str) -> Self {
        Self { b, o: 0, what }
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.o.checked_add(n).filter(|&e| e <= self.b.len());
        match end {
            Some(e) => {
                let s = &self.b[self.o..e];
                self.o = e;
                Ok(s)
            }
            None => Err(G2dError::Truncated {
                what: self.what,
                need: self.o.saturating_add(n),
                have: self.b.len(),
            }),
        }
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    pub fn u16(&mut self) -> Result<u16> {
        let s = self.take(2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }

    pub fn u32(&mut self) -> Result<u32> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    pub fn i16(&mut self) -> Result<i16> {
        Ok(self.u16()? as i16)
    }

    pub fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }

    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }

    /// A count that is about to drive `unit`-byte reads: rejected when the rest of the
    /// payload cannot hold that many units, so a hostile count never allocates.
    pub fn count(&mut self, unit: usize) -> Result<usize> {
        let n = self.u32()? as usize;
        let left = self.b.len() - self.o;
        if n.checked_mul(unit.max(1)).is_none_or(|need| need > left) {
            return Err(G2dError::Field {
                what: self.what,
                value: n as u64,
            });
        }
        Ok(n)
    }

    pub fn rest(&mut self) -> &'a [u8] {
        let s = &self.b[self.o..];
        self.o = self.b.len();
        s
    }

    pub fn left(&self) -> usize {
        self.b.len() - self.o
    }

    /// Require that the whole payload was consumed.
    pub fn end(&self) -> Result<()> {
        if self.o != self.b.len() {
            return Err(G2dError::Field {
                what: self.what,
                value: (self.b.len() - self.o) as u64,
            });
        }
        Ok(())
    }
}

/// Little-endian writer helpers.
pub(crate) trait Put {
    fn put16(&mut self, v: u16);
    fn put32(&mut self, v: u32);
}

impl Put for Vec<u8> {
    fn put16(&mut self, v: u16) {
        self.extend_from_slice(&v.to_le_bytes());
    }
    fn put32(&mut self, v: u32) {
        self.extend_from_slice(&v.to_le_bytes());
    }
}

/// Field error helper.
pub(crate) fn field(what: &'static str, value: u64) -> G2dError {
    G2dError::Field { what, value }
}
