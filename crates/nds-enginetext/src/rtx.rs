//! `.rtx` string tables of one engine (magic `"TXET"`, `'TEXT'` as a little-endian
//! `u32`). Unrelated to the Onyx engine's `TXET` texture object of the same code.
//!
//! The program loads the whole file into memory and indexes it (the loader is in our
//! decompiles; the accessor is reached through a vtable and not located yet). The
//! layout is from the corpus, where every file follows it exactly:
//!
//! ```text
//! "TXET"  u32 version (1)  u32 n  u32 string area offset (= 16 + 8 n)
//! n x { u16 flags (0), u16 length in UTF-16 units, u32 start in UTF-16 units }
//! strings: UTF-16LE, each followed by one NUL unit, back to back in table order
//! ```
//!
//! [`Rtx::to_bytes`] rebuilds the table from the strings, so a parse/write cycle is
//! byte-identical.

#[allow(unused_imports)]
use crate::prelude::*;
use nds_text::{Codec, TagStyle, TextEncoding};
use serde_json::{json, Value};

use crate::{bad, Result};

pub const MAGIC: &[u8; 4] = b"TXET";
const HEADER: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtxString {
    pub flags: u16,
    /// The string's UTF-16LE bytes (no terminator).
    pub utf16: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rtx {
    pub version: u32,
    pub strings: Vec<RtxString>,
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(o..o + 4)?.try_into().ok()?))
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?))
}

impl Rtx {
    /// Magic, version 1 and a string area right after an `n`-entry table.
    pub fn probe(d: &[u8]) -> bool {
        d.starts_with(MAGIC)
            && u32_at(d, 4) == Some(1)
            && match (u32_at(d, 8), u32_at(d, 12)) {
                (Some(n), Some(s)) => (n as u64) * 8 + HEADER as u64 == u64::from(s),
                _ => false,
            }
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return Err(bad("rtx: not a TXET string table"));
        }
        let n = u32_at(d, 8).unwrap() as usize;
        let area = u32_at(d, 12).unwrap() as usize;
        if area > d.len() {
            return Err(bad("rtx: table runs past the end"));
        }
        let mut strings = Vec::with_capacity(n);
        let mut at = 0usize; // next string start, in units
        for i in 0..n {
            let e = HEADER + i * 8;
            let flags = u16_at(d, e).ok_or_else(|| bad("rtx: truncated table"))?;
            let len = u16_at(d, e + 2).unwrap() as usize;
            let start = u32_at(d, e + 4).unwrap() as usize;
            if start != at {
                return Err(bad(format!(
                    "rtx: string {i} starts at unit {start}, expected {at}"
                )));
            }
            let b = area + 2 * start;
            let s = d
                .get(b..b + 2 * len + 2)
                .ok_or_else(|| bad(format!("rtx: string {i} runs past the end")))?;
            let (text, nul) = s.split_at(2 * len);
            if nul != [0, 0] || text.chunks_exact(2).any(|u| u == [0, 0]) {
                return Err(bad(format!(
                    "rtx: string {i} is not one NUL-terminated run"
                )));
            }
            strings.push(RtxString {
                flags,
                utf16: text.to_vec(),
            });
            at = start + len + 1;
        }
        if area + 2 * at != d.len() {
            return Err(bad("rtx: bytes after the last string"));
        }
        Ok(Self {
            version: u32_at(d, 4).unwrap(),
            strings,
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let n = self.strings.len();
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&(n as u32).to_le_bytes());
        out.extend_from_slice(&((HEADER + 8 * n) as u32).to_le_bytes());
        let mut at = 0u32;
        for s in &self.strings {
            if s.utf16.len() % 2 != 0 {
                return Err(bad("rtx: odd UTF-16 byte count"));
            }
            let len = u16::try_from(s.utf16.len() / 2).map_err(|_| bad("rtx: string too long"))?;
            out.extend_from_slice(&s.flags.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&at.to_le_bytes());
            at += u32::from(len) + 1;
        }
        for s in &self.strings {
            out.extend_from_slice(&s.utf16);
            out.extend_from_slice(&[0, 0]);
        }
        Ok(out)
    }

    /// The strings in the lossless escaped form.
    pub fn texts(&self) -> Vec<String> {
        let c = Codec::new(TextEncoding::Utf16Le, TagStyle::None);
        self.strings
            .iter()
            .map(|s| c.decode_all(&s.utf16).to_escaped())
            .collect()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "format": "rtx",
            "version": self.version,
            "strings": self.texts(),
            "flags": self.strings.iter().map(|s| s.flags).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_strictness() {
        let t = Rtx {
            version: 1,
            strings: vec![
                RtxString {
                    flags: 0,
                    utf16: "ab".encode_utf16().flat_map(u16::to_le_bytes).collect(),
                },
                RtxString {
                    flags: 0,
                    utf16: vec![],
                },
            ],
        };
        let b = t.to_bytes().unwrap();
        assert!(Rtx::probe(&b));
        assert_eq!(Rtx::parse(&b).unwrap(), t);
        assert_eq!(t.texts(), vec!["ab".to_string(), String::new()]);
        assert!(Rtx::parse(&b[..b.len() - 2]).is_err());
    }
}
