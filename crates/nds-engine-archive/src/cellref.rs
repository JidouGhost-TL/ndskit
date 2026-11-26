//! `CELL` (`.cel`): one engine's sprite manifests naming the character and palette files
//! a cell bank is drawn with.
//!
//! Typed from the engine's `.cel` loader in our decompiles: it compares the first 4
//! bytes with `"CELL"`, keeps the directory part of the `.cel` path, appends the
//! `u16 @ +0x08` bytes at `+0x0C` (the character file name) and loads that as character
//! data, appends the `u16 @ +0x0A` bytes that follow (the palette file name) and loads
//! that as a palette, and loads the `.cel` path with its extension replaced by `NCER`
//! as the cell bank. The word at `+0x04` only selects a load path (zero or not).
//!
//! ```text
//! 0x00 'CELL'  u32 flags  u16 char_len  u16 pal_len
//! 0x0C char_name[char_len] (NUL included)  pal_name[pal_len] (NUL included)
//! ```
//!
//! The parser requires the two names to end the file, each NUL-terminated.
//!
//! Another engine's `*cell.dat` files also start with `CELL`: [`CellPack`]. Its loader
//! (in our decompiles) reads two blocks, the second at `+0x0C + u32 @ +0x08`; for each
//! it allocates `u32 @ +0x04` bytes and LZ10-decodes the stream at `+0x0C` into them
//! (the first is the cell bank, the second the animation bank, whose first u32 is a
//! count). Every corpus file is a run of such blocks tiling the file, tagged `CELL` or
//! `ANIM`, each `u32 @ +0x08` the stream length; most hold one of each, one test file
//! holds fourteen `CELL` blocks then fourteen `ANIM` blocks (the loader reads the first
//! two):
//!
//! ```text
//! 'CELL' u32 decoded_size u32 stream_len  LZ10 stream
//! 'ANIM' u32 decoded_size u32 stream_len  LZ10 stream
//! ...
//! ```

#[allow(unused_imports)]
use crate::prelude::*;

use crate::{err, u16le, u32le, Result};

pub const MAGIC: &[u8; 4] = b"CELL";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellRef {
    pub flags: u32,
    /// Character file name, without its NUL.
    pub chars: Vec<u8>,
    /// Palette file name, without its NUL.
    pub palette: Vec<u8>,
}

fn name_ok(n: &[u8]) -> bool {
    n.split_last()
        .is_some_and(|(&z, s)| z == 0 && s.iter().all(|&b| (0x20..0x7F).contains(&b)))
}

impl CellRef {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= 14 && d.starts_with(MAGIC)
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return err("not a CELL manifest");
        }
        let a = u16le(d, 8)? as usize;
        let b = u16le(d, 10)? as usize;
        if 12 + a + b != d.len() {
            return err("CELL: name lengths do not end the file");
        }
        let (n1, n2) = (&d[12..12 + a], &d[12 + a..]);
        if !name_ok(n1) || !name_ok(n2) {
            return err("CELL: names are not NUL-terminated text");
        }
        Ok(Self {
            flags: u32le(d, 4)?,
            chars: n1[..a - 1].to_vec(),
            palette: n2[..b - 1].to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let (a, b) = (self.chars.len() + 1, self.palette.len() + 1);
        if a > 0xFFFF || b > 0xFFFF {
            return err("CELL: name too long");
        }
        let mut out = Vec::with_capacity(12 + a + b);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.flags.to_le_bytes());
        out.extend_from_slice(&(a as u16).to_le_bytes());
        out.extend_from_slice(&(b as u16).to_le_bytes());
        for n in [&self.chars, &self.palette] {
            out.extend_from_slice(n);
            out.push(0);
        }
        Ok(out)
    }
}

/// One block of a [`CellPack`]: its tag, declared decoded size and stored LZ10 stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackBlock {
    pub tag: [u8; 4],
    pub decoded_size: u32,
    pub stream: Vec<u8>,
}

/// A run of `CELL` / `ANIM` LZ10-coded banks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellPack {
    pub blocks: Vec<PackBlock>,
}

fn block(d: &[u8], o: usize) -> Result<(PackBlock, usize)> {
    let tag: [u8; 4] = match d.get(o..o + 4) {
        Some(t) if t == MAGIC || t == b"ANIM" => t.try_into().unwrap(),
        _ => return err("CELL pack: block tag"),
    };
    let n = u32le(d, o + 8)? as usize;
    let end = (o + 12)
        .checked_add(n)
        .filter(|&e| e <= d.len())
        .ok_or_else(|| crate::ArchiveError("CELL pack: block past the end".into()))?;
    if d.get(o + 12) != Some(&0x10) {
        return err("CELL pack: block stream is not LZ10");
    }
    Ok((
        PackBlock {
            tag,
            decoded_size: u32le(d, o + 4)?,
            stream: d[o + 12..end].to_vec(),
        },
        end,
    ))
}

impl CellPack {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= 28 && d.starts_with(MAGIC) && d[12] == 0x10
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return err("not a CELL pack");
        }
        let mut blocks = Vec::new();
        let mut o = 0;
        while o < d.len() {
            if blocks.len() >= 256 {
                return err("CELL pack: too many blocks");
            }
            let (b, end) = block(d, o)?;
            blocks.push(b);
            o = end;
        }
        if blocks.len() < 2 || !blocks.iter().any(|b| &b.tag == b"ANIM") {
            return err("CELL pack: no ANIM block");
        }
        Ok(Self { blocks })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for b in &self.blocks {
            out.extend_from_slice(&b.tag);
            out.extend_from_slice(&b.decoded_size.to_le_bytes());
            out.extend_from_slice(&(b.stream.len() as u32).to_le_bytes());
            out.extend_from_slice(&b.stream);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_rejects() {
        let c = CellRef {
            flags: 3,
            chars: b"a_01.NCGR".to_vec(),
            palette: b"p.NCLR".to_vec(),
        };
        let d = c.to_bytes().unwrap();
        assert_eq!(d.len(), 12 + 10 + 7);
        assert_eq!(CellRef::parse(&d).unwrap(), c);
        assert!(CellRef::parse(&d[..d.len() - 1]).is_err());
        let mut v = d.clone();
        v.push(0);
        assert!(CellRef::parse(&v).is_err());
        let mut z = d.clone();
        z[14] = 0;
        assert!(CellRef::parse(&z).is_err());
    }

    #[test]
    fn pack_round_trips() {
        let blk = |t: &[u8; 4], n: usize| PackBlock {
            tag: *t,
            decoded_size: 8,
            stream: [&[0x10u8, 8, 0, 0, 0][..], &vec![7; n]].concat(),
        };
        let p = CellPack {
            blocks: vec![blk(MAGIC, 8), blk(b"ANIM", 9)],
        };
        let d = p.to_bytes();
        assert!(CellRef::parse(&d).is_err());
        assert_eq!(CellPack::parse(&d).unwrap(), p);
        assert!(CellPack::parse(&d[..d.len() - 1]).is_err());
    }
}
