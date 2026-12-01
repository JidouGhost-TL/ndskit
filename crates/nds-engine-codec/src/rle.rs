//! `RLE!` files: one or more run-length blocks back to back.
//!
//! The engine's loader compares the four magic bytes one at a time, then dispatches on
//! the low two bits of the mode word: 0 decodes byte units, 1 decodes 16-bit units
//! (stored as two raw bytes), anything else does nothing. Files holding several blocks
//! are addressed through offset tables in the program code, not a directory.
//!
//! Block (little-endian):
//!
//! | offset | size | field                                                 |
//! |--------|------|-------------------------------------------------------|
//! | 0x0    | 4    | magic `"RLE!"`                                        |
//! | 0x4    | 4    | decoded size in bytes (the decoder reads 24 bits)     |
//! | 0x8    | 4    | stream length (unused by the decoder, always exact)   |
//! | 0xC    | 4    | mode: 0 = byte units, 1 = 16-bit units                |
//! | 0x10   | n    | stream                                                |
//!
//! Stream: a control byte `c`, `n = (c & 0x7F) + 1`; with the high bit set the next
//! unit repeats `n` times, else `n` units follow as they are; until the decoded size
//! is reached. A block that ends on an odd offset is followed by one `0x00` byte when
//! another block follows; after the last block that byte is optional.
//!
//! Another title's files align every block to 4 bytes instead (zero pad bytes, after
//! the last block as well): the program code addresses each block through an offset
//! table whose entries are the 4-aligned block starts, and the file loader rounds file
//! sizes up to 4. [`RleFile::parse`] reads the 2-byte layout first and the 4-byte one
//! when that fails; [`RleFile::align`] records which.
//!
//! The shipped encoder ([`encode_block`]) is greedy over runs of up to 128 equal
//! units: a run of three or more is a run token; a run of exactly two joins a pending
//! literal when it fits (literal length + 2 <= 128) and is a run token otherwise; a
//! single unit extends the literal; literals flush at 128 units and before a run.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{err, u32le, Result, MAX_OUTPUT};

/// The magic.
pub const MAGIC: &[u8; 4] = b"RLE!";
/// Block header length.
pub const HEADER_LEN: usize = 16;

/// One block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// 0 = byte units, 1 = 16-bit units.
    pub mode: u32,
    /// Decoded size.
    pub size: u32,
    /// The stored stream.
    pub stream: Vec<u8>,
}

/// A whole file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RleFile {
    pub blocks: Vec<Block>,
    /// The optional pad after the last block is present.
    pub final_pad: bool,
    /// Block alignment: 2 (the pad is one `0x00` after an odd end) or 4.
    pub align: u8,
}

pub fn is_rle(data: &[u8]) -> bool {
    data.len() >= HEADER_LEN && data.starts_with(MAGIC)
}

fn unit(mode: u32) -> usize {
    mode as usize + 1
}

/// Decode one stream to `size` bytes; returns the output and the bytes consumed.
pub fn decode_stream(s: &[u8], size: usize, mode: u32) -> Result<(Vec<u8>, usize)> {
    let u = unit(mode);
    let mut out = Vec::with_capacity(size);
    let mut i = 0;
    while out.len() < size {
        let c = *s
            .get(i)
            .ok_or_else(|| crate::CodecError("RLE!: stream truncated".into()))?;
        i += 1;
        let n = (c & 0x7F) as usize + 1;
        let take = if c & 0x80 != 0 { u } else { n * u };
        let src = s
            .get(i..i + take)
            .ok_or_else(|| crate::CodecError("RLE!: stream truncated".into()))?;
        if c & 0x80 != 0 {
            for _ in 0..n {
                out.extend_from_slice(src);
            }
        } else {
            out.extend_from_slice(src);
        }
        i += take;
        if out.len() > size {
            return err("RLE!: stream overruns the decoded size");
        }
    }
    Ok((out, i))
}

/// The shipped encoder's stream for `data` (see the module notes).
pub fn encode_block(data: &[u8], mode: u32) -> Result<Vec<u8>> {
    let u = unit(mode);
    if !data.len().is_multiple_of(u) {
        return err("RLE!: data is not a whole number of units");
    }
    let units: Vec<&[u8]> = data.chunks(u).collect();
    let n = units.len();
    let mut out = Vec::new();
    let mut lit: Vec<&[u8]> = Vec::new();
    let flush = |out: &mut Vec<u8>, lit: &mut Vec<&[u8]>| {
        for chunk in lit.chunks(128) {
            out.push(chunk.len() as u8 - 1);
            for x in chunk {
                out.extend_from_slice(x);
            }
        }
        lit.clear();
    };
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j < n && units[j] == units[i] && j - i < 128 {
            j += 1;
        }
        let r = j - i;
        if r == 2 && !lit.is_empty() && lit.len() + 2 <= 128 {
            lit.extend_from_slice(&units[i..j]);
            i = j;
            if lit.len() == 128 {
                flush(&mut out, &mut lit);
            }
        } else if r >= 2 {
            flush(&mut out, &mut lit);
            out.push(0x80 | (r - 1) as u8);
            out.extend_from_slice(units[i]);
            i = j;
        } else {
            lit.push(units[i]);
            i += 1;
            if lit.len() == 128 {
                flush(&mut out, &mut lit);
            }
        }
    }
    flush(&mut out, &mut lit);
    Ok(out)
}

impl Block {
    pub fn decode(&self) -> Result<Vec<u8>> {
        decode_stream(&self.stream, self.size as usize, self.mode).map(|(o, _)| o)
    }

    /// A block holding `data` with the shipped encoder's stream.
    pub fn encode(data: &[u8], mode: u32) -> Result<Self> {
        Ok(Self {
            mode,
            size: data.len() as u32,
            stream: encode_block(data, mode)?,
        })
    }
}

impl RleFile {
    /// Strict parse: blocks back to back to the end of the file, each with a known
    /// mode, a 24-bit size, and a stream that decodes to exactly that size using
    /// exactly its declared length; zero pad bytes only where the layout allows them.
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::parse_aligned(data, 2).or_else(|e| Self::parse_aligned(data, 4).map_err(|_| e))
    }

    fn parse_aligned(data: &[u8], align: u8) -> Result<Self> {
        let a = align as usize;
        let mut p = 0;
        let mut blocks = Vec::new();
        let mut final_pad = false;
        while p < data.len() {
            if data.get(p..p + 4) != Some(MAGIC.as_slice()) {
                return err(format!("RLE!: no block magic at {p:#x}"));
            }
            let size =
                u32le(data, p + 4).ok_or_else(|| crate::CodecError("RLE!: short header".into()))?;
            let len = u32le(data, p + 8)
                .ok_or_else(|| crate::CodecError("RLE!: short header".into()))?
                as usize;
            let mode = u32le(data, p + 12)
                .ok_or_else(|| crate::CodecError("RLE!: short header".into()))?;
            if mode > 1 {
                return err(format!("RLE!: mode {mode}"));
            }
            if size >> 24 != 0 || size as usize > MAX_OUTPUT {
                return err(format!("RLE!: size {size:#x} wider than 24 bits"));
            }
            let s = data
                .get(p + HEADER_LEN..p + HEADER_LEN + len)
                .ok_or_else(|| crate::CodecError("RLE!: stream past the end".into()))?;
            let (_, used) = decode_stream(s, size as usize, mode)?;
            if used != len {
                return err(format!("RLE!: stream uses {used} of {len} bytes"));
            }
            blocks.push(Block {
                mode,
                size,
                stream: s.to_vec(),
            });
            let mut e = p + HEADER_LEN + len;
            if !e.is_multiple_of(a) && e < data.len() {
                let padded = e.next_multiple_of(a);
                if data
                    .get(e..padded)
                    .is_none_or(|z| z.iter().any(|&b| b != 0))
                {
                    return err("RLE!: pad bytes not zero");
                }
                e = padded;
                final_pad = e == data.len();
            }
            p = e;
        }
        if blocks.is_empty() {
            return err("RLE!: empty");
        }
        Ok(Self {
            blocks,
            final_pad,
            align,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::new();
        for (k, b) in self.blocks.iter().enumerate() {
            v.extend_from_slice(MAGIC);
            v.extend_from_slice(&b.size.to_le_bytes());
            v.extend_from_slice(&(b.stream.len() as u32).to_le_bytes());
            v.extend_from_slice(&b.mode.to_le_bytes());
            v.extend_from_slice(&b.stream);
            let last = k + 1 == self.blocks.len();
            if !last || self.final_pad {
                v.resize(v.len().next_multiple_of(self.align.max(1) as usize), 0);
            }
        }
        v
    }

    /// The same layout (block modes and sizes, pad) with every block's stream rewritten
    /// by the shipped encoder from `decoded`, the blocks' outputs back to back.
    pub fn reencode_from(&self, decoded: &[u8]) -> Result<Self> {
        let mut at = 0;
        let mut blocks = Vec::with_capacity(self.blocks.len());
        for b in &self.blocks {
            let part = decoded
                .get(at..at + b.size as usize)
                .ok_or_else(|| crate::CodecError("RLE!: decoded data too short".into()))?;
            blocks.push(Block::encode(part, b.mode)?);
            at += b.size as usize;
        }
        if at != decoded.len() {
            return err("RLE!: decoded data longer than the blocks");
        }
        Ok(Self {
            blocks,
            final_pad: self.final_pad,
            align: self.align,
        })
    }

    /// [`RleFile::reencode_from`] this file's own decoded blocks.
    pub fn reencode(&self) -> Result<Self> {
        let mut d = Vec::new();
        for b in &self.blocks {
            d.extend_from_slice(&b.decode()?);
        }
        self.reencode_from(&d)
    }

    /// The byte range of each block (header through stream, pad excluded).
    pub fn block_ranges(&self) -> Vec<(usize, usize)> {
        let mut p = 0;
        self.blocks
            .iter()
            .map(|b| {
                let r = (p, HEADER_LEN + b.stream.len());
                p += r.1;
                p = p.next_multiple_of(self.align.max(1) as usize);
                r
            })
            .collect()
    }
}

/// Decode a file of exactly one block.
pub fn decode_single(data: &[u8]) -> Result<Vec<u8>> {
    let f = RleFile::parse(data)?;
    if f.blocks.len() != 1 {
        return err(format!("RLE!: {} blocks", f.blocks.len()));
    }
    f.blocks[0].decode()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn encoder_rules_and_layout() {
        // literal a, the pair bb joins it, run of 4 c, single d.
        let s = encode_block(b"abbccccd", 0).unwrap();
        assert_eq!(s, [2, b'a', b'b', b'b', 0x83, b'c', 0, b'd']);
        // A pair with no pending literal is a run.
        assert_eq!(encode_block(b"aab", 0).unwrap(), [0x81, b'a', 0, b'b']);
        let f = RleFile {
            blocks: vec![
                Block::encode(b"xy", 0).unwrap(),
                Block::encode(&[1, 2, 1, 2, 1, 2], 1).unwrap(),
            ],
            final_pad: true,
            align: 2,
        };
        let b = f.to_bytes();
        let p = RleFile::parse(&b).unwrap();
        assert_eq!(p, f);
        assert_eq!(p.blocks[1].decode().unwrap(), [1, 2, 1, 2, 1, 2]);
        assert_eq!(p.block_ranges()[1].0, 20);
        assert_eq!(b.len(), 40);
    }

    #[test]
    fn four_byte_alignment() {
        let f = RleFile {
            blocks: vec![
                Block::encode(b"x", 0).unwrap(),
                Block::encode(b"yz", 0).unwrap(),
            ],
            final_pad: true,
            align: 4,
        };
        let b = f.to_bytes();
        assert_eq!(b.len(), 20 + 20);
        assert_eq!(RleFile::parse(&b).unwrap(), f);
        assert_eq!(f.block_ranges()[1].0, 20);
    }
}
