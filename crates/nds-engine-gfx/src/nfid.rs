//! `NFID` (`.fnt`): one engine's font glyph metrics.
//!
//! Typed from the engine's font-metrics reader in our decompiles. It reads the file as
//! a stream: a u32 compared with `'NFID'`, one u32 it skips, a u32 compared with
//! `'FHDR'`, one u32 skipped, then the glyph count (u32) and one u32 metric it keeps;
//! a u32 compared with `'FSYM'`, one u32 skipped, and then, once per glyph, a u16 code
//! followed by seven u32 values (30 bytes on file; the reader widens each record to a
//! 32-byte entry and indexes codes below 256 directly). Nothing after the glyph table
//! is read.
//!
//! ```text
//! 0x00 'NFID' u32 size   'FHDR' u32 size   u32 glyphs  u32 metric
//! 0x18 'FSYM' u32 size   glyphs x { u16 code, u32 v[7] }
//!      [ 'FDSC' u32 len  description[len] ]   (not read)
//! ```
//!
//! The skipped size words are either the chunk sizes (`file - 8`, `8`, `glyphs * 30`)
//! or `0xDEADBEEF` in every corpus file; they and the bytes after the glyph table (an
//! `FDSC` description chunk or nothing) are kept as stored, so the write is exact.

#[allow(unused_imports)]
use crate::prelude::*;

use crate::error::{field, Error, Result};

pub const MAGIC: &[u8; 4] = b"NFID";
const HEADER: usize = 0x20;
const RECORD: usize = 30;
/// The most glyphs the reader accepts.
const MAX_GLYPHS: u32 = 0x10000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyph {
    pub code: u16,
    /// The seven u32 values in file order (the last three are read signed).
    pub values: [u32; 7],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nfid {
    /// The three skipped size words (`+0x04`, `+0x0C`, `+0x1C`) as stored.
    pub size_words: [u32; 3],
    /// `u32 @ +0x14`, kept by the reader.
    pub metric: u32,
    pub glyphs: Vec<Glyph>,
    /// Everything after the glyph table (an `FDSC` chunk, or empty).
    pub tail: Vec<u8>,
}

fn u32at(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

impl Nfid {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= HEADER
            && d.starts_with(MAGIC)
            && &d[8..12] == b"FHDR"
            && &d[0x18..0x1C] == b"FSYM"
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return Err(Error::BadMagic);
        }
        let n = u32at(d, 0x10);
        if n > MAX_GLYPHS {
            return Err(field("NFID glyph count", n));
        }
        let end = HEADER + RECORD * n as usize;
        if end > d.len() {
            return Err(Error::Truncated {
                what: "NFID glyph table",
                need: end,
                have: d.len(),
            });
        }
        let glyphs = d[HEADER..end]
            .chunks_exact(RECORD)
            .map(|r| Glyph {
                code: u16::from_le_bytes([r[0], r[1]]),
                values: core::array::from_fn(|k| u32at(r, 2 + 4 * k)),
            })
            .collect();
        Ok(Self {
            size_words: [u32at(d, 4), u32at(d, 0xC), u32at(d, 0x1C)],
            metric: u32at(d, 0x14),
            glyphs,
            tail: d[end..].to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + RECORD * self.glyphs.len() + self.tail.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.size_words[0].to_le_bytes());
        out.extend_from_slice(b"FHDR");
        out.extend_from_slice(&self.size_words[1].to_le_bytes());
        out.extend_from_slice(&(self.glyphs.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.metric.to_le_bytes());
        out.extend_from_slice(b"FSYM");
        out.extend_from_slice(&self.size_words[2].to_le_bytes());
        for g in &self.glyphs {
            out.extend_from_slice(&g.code.to_le_bytes());
            for v in g.values {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out.extend_from_slice(&self.tail);
        out
    }

    /// The `FDSC` description text, when the tail is exactly one such chunk.
    pub fn description(&self) -> Option<String> {
        let t = &self.tail;
        if t.len() < 8 || &t[..4] != b"FDSC" || u32at(t, 4) as usize != t.len() - 8 {
            return None;
        }
        Some(String::from_utf8_lossy(&t[8..]).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(tail: &[u8]) -> Nfid {
        Nfid {
            size_words: [0xDEAD_BEEF; 3],
            metric: 13,
            glyphs: (0..3u16)
                .map(|c| Glyph {
                    code: 32 + c,
                    values: [c as u32, 1, 2, 3, 4, u32::MAX, 0],
                })
                .collect(),
            tail: tail.to_vec(),
        }
    }

    #[test]
    fn round_trips_with_and_without_description() {
        let mut fdsc = b"FDSC".to_vec();
        fdsc.extend_from_slice(&5u32.to_le_bytes());
        fdsc.extend_from_slice(b"hello");
        for t in [&[][..], &fdsc[..]] {
            let d = sample(t).to_bytes();
            let s = Nfid::parse(&d).unwrap();
            assert_eq!(s, sample(t));
            assert_eq!(s.to_bytes(), d);
        }
        assert_eq!(
            Nfid::parse(&sample(&fdsc).to_bytes())
                .unwrap()
                .description()
                .as_deref(),
            Some("hello")
        );
    }

    #[test]
    fn rejects_malformed() {
        let d = sample(&[]).to_bytes();
        assert!(Nfid::parse(&d[..d.len() - 1]).is_err());
        let mut v = d.clone();
        v[8] = b'X';
        assert!(Nfid::parse(&v).is_err());
        assert!(Nfid::parse(b"NFID").is_err());
    }
}
