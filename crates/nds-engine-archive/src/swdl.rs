//! `swdl` sound banks (`.swd`): one sound engine's wave and program banks.
//!
//! Typed from the engine's bank loader in our decompiles. A header check reads the
//! first word big-endian and compares it with `'swdl'`, requires `u16 @ +0x0C` to be
//! `0x0415`, and returns `u16 @ +0x0E` as the bank id. The loader then copies the wave
//! and program slot counts (`u16 @ +0x46`, `u16 @ +0x48`) and two bytes (`+0x4A`, and
//! the bank mode `+0x4B`), and walks chunks from `+0x50`: it reads each tag
//! big-endian, records the payload (`chunk + 0x10`) of `wavi`, `prgi`, `kgrp` and
//! `pcmd`, and moves to `chunk + align_up(0x10 + size, align)` with `size = u32 @
//! +0x0C` and `align = u8 @ +0x08`, until the tag is `'eod '`. Mode 0 requires `wavi`,
//! `prgi` and `pcmd`; mode 1 is refused by this loader; mode 2 keeps `u16 @ +0x40`.
//!
//! ```text
//! 0x00 'swdl'  u32 0  u32 file_size  u16 0x0415  u16 id
//! 0x10 .. 0x50  bank header (name, slot counts at 0x46/0x48, flags at 0x4A/0x4B; kept as stored)
//! 0x50 chunks:  tag[4]  u32 word  u32 align (0x10)  u32 size | payload | pad to align
//!      ... 'eod ' with size 0, ending the file
//! ```
//!
//! The alignment gaps are not zero in most corpus files (the converter leaves stale
//! words there), so each chunk keeps its pad bytes and the write is exact. Payloads stay
//! opaque.

#[allow(unused_imports)]
use crate::prelude::*;

use crate::{align, err, u16le, u32le, ArchiveError, Result};

pub const MAGIC: &[u8; 4] = b"swdl";
pub const VERSION: u16 = 0x0415;
pub const END: &[u8; 4] = b"eod ";
const HEADER: usize = 0x50;
const MAX_CHUNKS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub tag: [u8; 4],
    /// `u32 @ +0x04` (`00 00 15 04` in the corpus); not read by the loader.
    pub word: u32,
    /// `u32 @ +0x08`: its low byte is the alignment the loader steps by.
    pub align: u32,
    pub payload: Vec<u8>,
    /// The bytes between the payload end and the next chunk, as stored.
    pub pad: Vec<u8>,
}

impl Chunk {
    fn step(&self) -> usize {
        (self.align & 0xff) as usize
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swdl {
    /// `u32 @ +0x04` (0 in the corpus).
    pub reserved: u32,
    /// `u16 @ +0x0E`, returned by the header check.
    pub id: u16,
    /// `0x10..0x50` as stored; see the accessors for the fields the loader reads.
    pub header: Vec<u8>,
    /// The chunks before `eod `, in file order.
    pub chunks: Vec<Chunk>,
    /// The `eod ` chunk (its size is 0).
    pub end: Chunk,
}

impl Swdl {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= HEADER + 16 && d.starts_with(MAGIC)
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return err("not a swdl bank");
        }
        if u32le(d, 8)? as usize != d.len() {
            return err("swdl: file size field does not match");
        }
        if u16le(d, 0xC)? != VERSION {
            return err(format!("swdl: version {:#06x}", u16le(d, 0xC)?));
        }
        let mut chunks = Vec::new();
        let mut o = HEADER;
        let end = loop {
            if chunks.len() > MAX_CHUNKS {
                return err("swdl: too many chunks");
            }
            if o + 16 > d.len() {
                return err("swdl: chunk header past the end (no 'eod ')");
            }
            let tag: [u8; 4] = d[o..o + 4].try_into().unwrap();
            let align_field = u32le(d, o + 8)?;
            let step = (align_field & 0xff) as usize;
            if !step.is_power_of_two() {
                return err(format!("swdl: chunk alignment {step}"));
            }
            let size = u32le(d, o + 0xC)? as usize;
            let pay_end = (o + 16)
                .checked_add(size)
                .filter(|&e| e <= d.len())
                .ok_or_else(|| ArchiveError("swdl: chunk payload past the end".into()))?;
            let next = o + align(16 + size, step);
            if next > d.len() {
                return err("swdl: chunk alignment runs past the end");
            }
            let c = Chunk {
                tag,
                word: u32le(d, o + 4)?,
                align: align_field,
                payload: d[o + 16..pay_end].to_vec(),
                pad: d[pay_end..next].to_vec(),
            };
            if &tag == END {
                if size != 0 || next != d.len() {
                    return err("swdl: 'eod ' is not an empty chunk ending the file");
                }
                break c;
            }
            if !tag.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
                return err("swdl: chunk tag is not printable");
            }
            chunks.push(c);
            o = next;
        };
        if chunks.is_empty() {
            return err("swdl: no chunks");
        }
        Ok(Self {
            reserved: u32le(d, 4)?,
            id: u16le(d, 0xE)?,
            header: d[0x10..HEADER].to_vec(),
            chunks,
            end,
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        if self.header.len() != HEADER - 0x10 {
            return err("swdl: header block must be 0x40 bytes");
        }
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.reserved.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&self.id.to_le_bytes());
        out.extend_from_slice(&self.header);
        for c in self.chunks.iter().chain(core::iter::once(&self.end)) {
            let step = c.step();
            if !step.is_power_of_two()
                || align(16 + c.payload.len(), step) != 16 + c.payload.len() + c.pad.len()
            {
                return err("swdl: chunk padding does not reach the alignment");
            }
            out.extend_from_slice(&c.tag);
            out.extend_from_slice(&c.word.to_le_bytes());
            out.extend_from_slice(&c.align.to_le_bytes());
            out.extend_from_slice(&(c.payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&c.payload);
            out.extend_from_slice(&c.pad);
        }
        let n = out.len() as u32;
        out[8..12].copy_from_slice(&n.to_le_bytes());
        Ok(out)
    }

    fn h16(&self, at: usize) -> u16 {
        u16::from_le_bytes([self.header[at - 0x10], self.header[at - 0x10 + 1]])
    }

    /// Wave slots (`u16 @ +0x46`).
    pub fn wave_slots(&self) -> u16 {
        self.h16(0x46)
    }

    /// Program slots (`u16 @ +0x48`).
    pub fn program_slots(&self) -> u16 {
        self.h16(0x48)
    }

    /// Bank mode (`u8 @ +0x4B`): 0 needs `wavi`, `prgi` and `pcmd`; 2 keeps `u16 @ +0x40`.
    pub fn mode(&self) -> u8 {
        self.header[0x4B - 0x10]
    }

    /// The bank name in the header (`0x20..0x30`, NUL-padded).
    pub fn name(&self) -> String {
        let n = &self.header[0x10..0x20];
        let n = n.split(|&b| b == 0).next().unwrap_or(&[]);
        String::from_utf8_lossy(n).into_owned()
    }

    pub fn chunk(&self, tag: &[u8; 4]) -> Option<&Chunk> {
        self.chunks.iter().find(|c| &c.tag == tag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(tag: &[u8; 4], payload: Vec<u8>, pad_fill: u8) -> Chunk {
        let pad = vec![pad_fill; align(16 + payload.len(), 16) - 16 - payload.len()];
        Chunk {
            tag: *tag,
            word: 0x0415_0000,
            align: 0x10,
            payload,
            pad,
        }
    }

    fn sample() -> Swdl {
        let mut header = vec![0u8; 0x40];
        header[0x10..0x15].copy_from_slice(b"bank1");
        header[0x46 - 0x10] = 2;
        Swdl {
            reserved: 0,
            id: 7,
            header,
            chunks: vec![
                chunk(b"wavi", vec![1; 6], 0xAA),
                chunk(b"prgi", vec![2; 16], 0),
                chunk(b"pcmd", vec![3; 3], 0x55),
            ],
            end: chunk(END, Vec::new(), 0),
        }
    }

    #[test]
    fn round_trips() {
        let d = sample().to_bytes().unwrap();
        let s = Swdl::parse(&d).unwrap();
        assert_eq!(s, sample());
        assert_eq!(s.to_bytes().unwrap(), d);
        assert_eq!(s.wave_slots(), 2);
        assert_eq!(s.name(), "bank1");
        assert_eq!(s.chunk(b"pcmd").unwrap().payload, vec![3; 3]);
    }

    #[test]
    fn rejects_malformed() {
        let d = sample().to_bytes().unwrap();
        assert!(Swdl::parse(&d[..d.len() - 1]).is_err());
        let mut v = d.clone();
        v[0xC] = 0x16;
        assert!(Swdl::parse(&v).is_err());
        let mut noend = d.clone();
        let n = noend.len();
        noend[n - 16..n - 12].copy_from_slice(b"xxxx");
        assert!(Swdl::parse(&noend).is_err());
        assert!(Swdl::parse(b"swdl").is_err());
    }
}
