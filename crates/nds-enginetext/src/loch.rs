//! `LOCH` string tables (`.loc`, often `.loc.z`): one engine's localized text.
//!
//! Typed from the engine's string lookup in our decompiles. The loader builds
//! `locale/<language>.loc.z`, loads it, and installs the buffer in the string manager;
//! the lookup (given a string id) then does, reading every field with an unaligned
//! little-endian helper:
//!
//! 1. `flags = u32 @ +0x08`; when bit 0 is set the id is first remapped through a table
//!    at `u32 @ +0x04` (no corpus file sets it, so this reader rejects it);
//! 2. `section = file + u32 @ (0x10 + 4 * u16 @ +0x0E)`: the selected section;
//! 3. if `id < u32 @ section + 0x0C`, the string is `section + u32 @ section + 0x10 + 4 * id`.
//!
//! The magic is never compared. The layout below is that reader's, checked on every
//! corpus file (all of them have one section, selected as section 0):
//!
//! ```text
//! 0x00 'LOCH'  u32 remap_offset  u32 flags  u16 sections  u16 selected
//! 0x10 u32 section_offset[sections]              (from the start of the file)
//! section: 'LOCL'  u32 size (to the end of the section)  u32 reserved  u32 count
//!          +0x10 u32 string_offset[count]         (from the start of the section)
//!          strings: UTF-16LE, NUL-terminated, back to back to the end of the section
//! ```
//!
//! A string is the bytes from its offset to the next one (the last to the end of the
//! section), NUL padding included, so the write is exact.

#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Endian;
use formatkit_layout::{
    pack_counted_offset_array, parse_counted_offset_array_with_count, CountedOffsetArraySpec,
    IntWidth, PackPolicy,
};

use crate::{bad, Result};

pub const MAGIC: &[u8; 4] = b"LOCH";
pub const SECTION_MAGIC: &[u8; 4] = b"LOCL";
const MAX_STRINGS: usize = 1 << 20;
const MAX_SECTIONS: usize = 64;

/// The section's string offsets: `count` u32 at +0x10, from the section start.
const STRINGS: CountedOffsetArraySpec =
    CountedOffsetArraySpec::new(0x10, 0, IntWidth::U32, Endian::Little, MAX_STRINGS);

fn u32at(d: &[u8], o: usize) -> Result<u32> {
    d.get(o..o + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .ok_or_else(|| bad(format!("LOCH: truncated at {o:#x}")))
}

fn u16at(d: &[u8], o: usize) -> Result<u16> {
    d.get(o..o + 2)
        .map(|b| u16::from_le_bytes(b.try_into().unwrap()))
        .ok_or_else(|| bad(format!("LOCH: truncated at {o:#x}")))
}

/// One `LOCL` section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// `u32 @ +0x08`, not read by the lookup (0 in every corpus file).
    pub reserved: u32,
    /// Each string's stored bytes (UTF-16LE with its NUL padding).
    pub strings: Vec<Vec<u8>>,
}

impl Section {
    fn parse(d: &[u8]) -> Result<Self> {
        if d.len() < 0x10 || &d[..4] != SECTION_MAGIC {
            return Err(bad("LOCH: section is not LOCL"));
        }
        if u32at(d, 4)? as usize != d.len() {
            return Err(bad("LOCH: LOCL size does not reach the end of the section"));
        }
        let count = u32at(d, 0xC)? as usize;
        if count == 0 {
            return Err(bad("LOCH: empty section"));
        }
        let spans = parse_counted_offset_array_with_count(d, &STRINGS, count)
            .map_err(|e| bad(format!("LOCH: string table: {e}")))?;
        if spans[0].offset as usize != 0x10 + 4 * count {
            return Err(bad("LOCH: strings do not start after the offset table"));
        }
        let mut strings = Vec::with_capacity(count);
        for s in &spans {
            let b = s.slice(d).ok_or_else(|| bad("LOCH: string out of range"))?;
            if b.len() < 2 || b.len() % 2 != 0 || b[b.len() - 2..] != [0, 0] {
                return Err(bad(format!(
                    "LOCH: string {} is not NUL-terminated UTF-16",
                    s.index
                )));
            }
            strings.push(b.to_vec());
        }
        Ok(Self {
            reserved: u32at(d, 8)?,
            strings,
        })
    }

    fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut head = Vec::with_capacity(16);
        head.extend_from_slice(SECTION_MAGIC);
        head.extend_from_slice(&[0; 4]);
        head.extend_from_slice(&self.reserved.to_le_bytes());
        head.extend_from_slice(&(self.strings.len() as u32).to_le_bytes());
        let payloads: Vec<&[u8]> = self.strings.iter().map(Vec::as_slice).collect();
        let mut out = pack_counted_offset_array(&STRINGS, &PackPolicy::TIGHT, &head, &payloads)
            .map_err(|e| bad(format!("LOCH: {e}")))?;
        let n = out.len() as u32;
        out[4..8].copy_from_slice(&n.to_le_bytes());
        Ok(out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loch {
    /// `u32 @ +0x04`: where the id remap table would be (used only with flag bit 0).
    pub remap_offset: u32,
    /// `u32 @ +0x08`; bit 0 = remap ids (rejected: no corpus file sets it).
    pub flags: u32,
    /// `u16 @ +0x0E`: the section the lookup reads.
    pub selected: u16,
    /// Sections in file order, back to back after the section offset table.
    pub sections: Vec<Section>,
}

impl Loch {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= 0x24 && d.starts_with(MAGIC)
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return Err(bad("not a LOCH file"));
        }
        let flags = u32at(d, 8)?;
        if flags & 1 != 0 {
            return Err(bad("LOCH: id remap (flag bit 0) not supported"));
        }
        let n = u16at(d, 0xC)? as usize;
        let selected = u16at(d, 0xE)?;
        if n == 0 || n > MAX_SECTIONS || selected as usize >= n {
            return Err(bad(format!("LOCH: {n} sections, selected {selected}")));
        }
        let mut at = 0x10 + 4 * n;
        let mut sections = Vec::with_capacity(n);
        for k in 0..n {
            let off = u32at(d, 0x10 + 4 * k)? as usize;
            if off != at {
                return Err(bad(format!(
                    "LOCH: section {k} is not where the previous one ends"
                )));
            }
            let size = u32at(d, off + 4)? as usize;
            let end = off
                .checked_add(size)
                .filter(|&e| e <= d.len())
                .ok_or_else(|| bad("LOCH: section out of range"))?;
            sections.push(Section::parse(&d[off..end])?);
            at = end;
        }
        if at != d.len() {
            return Err(bad("LOCH: bytes after the last section"));
        }
        Ok(Self {
            remap_offset: u32at(d, 4)?,
            flags,
            selected,
            sections,
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let n = self.sections.len();
        if n == 0 || n > MAX_SECTIONS || self.selected as usize >= n || self.flags & 1 != 0 {
            return Err(bad("LOCH: sections, selection or flags out of range"));
        }
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.remap_offset.to_le_bytes());
        out.extend_from_slice(&self.flags.to_le_bytes());
        out.extend_from_slice(&(n as u16).to_le_bytes());
        out.extend_from_slice(&self.selected.to_le_bytes());
        let bodies = self
            .sections
            .iter()
            .map(Section::to_bytes)
            .collect::<Result<Vec<_>>>()?;
        let mut at = 0x10 + 4 * n;
        for b in &bodies {
            out.extend_from_slice(&(at as u32).to_le_bytes());
            at += b.len();
        }
        for b in bodies {
            out.extend_from_slice(&b);
        }
        Ok(out)
    }

    /// The selected section's strings as text (to the first NUL; unpaired surrogates
    /// replaced).
    pub fn texts(&self) -> Vec<String> {
        self.sections[self.selected as usize]
            .strings
            .iter()
            .map(|b| {
                let units: Vec<u16> = b
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&u| u != 0)
                    .collect();
                String::from_utf16_lossy(&units)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(s: &str, pad: usize) -> Vec<u8> {
        let mut v: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
        v.extend(std::iter::repeat_n(0, 2 * pad));
        v
    }

    fn sample() -> Loch {
        Loch {
            remap_offset: 0x14,
            flags: 0,
            selected: 0,
            sections: vec![Section {
                reserved: 0,
                strings: vec![utf16("Play", 2), utf16("Options", 1), utf16("", 1)],
            }],
        }
    }

    #[test]
    fn round_trips() {
        let d = sample().to_bytes().unwrap();
        assert_eq!(&d[0x14..0x18], SECTION_MAGIC);
        assert_eq!(u32at(&d, 0x18).unwrap() as usize + 0x14, d.len());
        let l = Loch::parse(&d).unwrap();
        assert_eq!(l, sample());
        assert_eq!(l.to_bytes().unwrap(), d);
        assert_eq!(l.texts(), ["Play", "Options", ""]);
    }

    #[test]
    fn rejects_malformed() {
        let d = sample().to_bytes().unwrap();
        assert!(Loch::parse(&d[..d.len() - 2]).is_err());
        let mut remap = d.clone();
        remap[8] = 1;
        assert!(Loch::parse(&remap).is_err());
        let mut nonul = d.clone();
        let n = nonul.len();
        nonul[n - 1] = b'x';
        assert!(Loch::parse(&nonul).is_err());
        let mut sel = d.clone();
        sel[0xE] = 1;
        assert!(Loch::parse(&sel).is_err());
        assert!(Loch::parse(b"LOCH").is_err());
    }
}
