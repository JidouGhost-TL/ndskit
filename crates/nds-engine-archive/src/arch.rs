//! `ARCH` archives, in the two unrelated layouts that share the magic.
//!
//! **Flat** (one engine family's `.arch`; its loader checks the word `"ARCH"`, treats
//! anything else as one member, returns the count at `+4`, member `i` at
//! `base + off[i]` with offset 0 meaning none, and its size from the second table):
//!
//! | offset      | size | field                        |
//! |-------------|------|------------------------------|
//! | 0x0         | 4    | magic `"ARCH"`               |
//! | 0x4         | 4    | member count `n`             |
//! | 0x8         | 4·n  | member offsets               |
//! | 0x8 + 4·n   | 4·n  | member sizes                 |
//!
//! Members follow in table order, each at the next 4-byte boundary (zero padding); an
//! empty slot is `(0, 0)` and takes no space; the file ends zero-padded to 4 bytes.
//! A count of 0 is an empty archive (the 8-byte header alone): the loader's member
//! loops run `while i < count` behind a `0 < count` test.
//!
//! **Indexed** (another engine's `.arc`; its loader reads the count and four section
//! offsets, then per entry the stored size, unpacked size, data offset, name offset and
//! a flag; flag 0 is copied, flag 1 goes through the byte-pair decoder):
//!
//! | offset | size | field                                       |
//! |--------|------|---------------------------------------------|
//! | 0x0    | 4    | magic `"ARCH"`                              |
//! | 0x4    | 4    | member count `n`                            |
//! | 0x8    | 4    | names offset (0x20)                         |
//! | 0xC    | 4    | entries offset                              |
//! | 0x10   | 4    | index offset                                |
//! | 0x14   | 4    | data offset                                 |
//! | 0x18   | 8    | zero                                        |
//!
//! Names block: u32 block size, u32 `n`, NUL-terminated names in entry order, zero
//! padded to 16. Entries (16 bytes each, section padded to 16): u32 stored size, u32
//! unpacked size, u32 offset from the data section, u16 name offset from the names
//! block, i8 flag, u8 zero. Index (4 bytes each, padded to 16): u16 entry, u16 name
//! offset, sorted bytewise by name. Data: members in entry order, each zero-padded
//! to 16.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{align, err, u32le, Member, Result};
use formatkit_layout::{
    FixedRecordTableSpec, IntFieldSpec, NameEncoding, NamePoolSpec, OffsetBase, SizeMode,
    TableParseOptions, TableTermination,
};
use nds_engine_codec::bpe;

/// The magic.
pub const MAGIC: &[u8; 4] = b"ARCH";

/// A flat-layout member slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Slot {
    /// `(0, 0)`: no member.
    Empty,
    /// A member's bytes.
    Data(Vec<u8>),
}

/// A flat-layout archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatArch {
    pub slots: Vec<Slot>,
}

/// One indexed-layout member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedEntry {
    pub name: String,
    /// Stored bytes.
    pub stored: Vec<u8>,
    /// Size after the codec.
    pub unpacked: u32,
    /// 0 = stored, 1 = byte-pair coded.
    pub flag: i8,
}

/// An indexed-layout archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedArch {
    pub entries: Vec<IndexedEntry>,
}

/// Either layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arch {
    Flat(FlatArch),
    Indexed(IndexedArch),
}

/// Whether `data` starts with the magic.
pub fn is_arch(data: &[u8]) -> bool {
    data.len() >= 8 && data.starts_with(MAGIC)
}

impl Arch {
    /// Parse whichever layout `data` is in: the indexed one when its names section sits
    /// at 0x20 with zero reserved words, else the flat one.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !is_arch(data) {
            return err("ARCH: bad magic");
        }
        if data.len() >= 0x28
            && u32le(data, 8)? == 0x20
            && u32le(data, 0x18)? == 0
            && u32le(data, 0x1C)? == 0
            && u32le(data, 0x24)? == u32le(data, 4)?
        {
            if let Ok(a) = IndexedArch::parse(data) {
                return Ok(Self::Indexed(a));
            }
        }
        FlatArch::parse(data).map(Self::Flat)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::Flat(a) => a.to_bytes(),
            Self::Indexed(a) => a.to_bytes(),
        }
    }

    /// `"flat"` or `"indexed"`.
    pub fn layout(&self) -> &'static str {
        match self {
            Self::Flat(_) => "flat",
            Self::Indexed(_) => "indexed",
        }
    }

    /// The members with their offsets in the file (empty flat slots are left out).
    pub fn members(&self) -> Vec<Member> {
        match self {
            Self::Flat(a) => a.members(),
            Self::Indexed(a) => a.members(),
        }
    }
}

/// Decode a member's stored bytes through its codec.
pub fn decode_member(m: &Member) -> Result<Vec<u8>> {
    match m.codec {
        None => Ok(m.stored.clone()),
        Some("bpe") => bpe::decode(&m.stored).map_err(|e| crate::ArchiveError(e.0)),
        Some(c) => err(format!("ARCH: unknown codec {c}")),
    }
}

impl FlatArch {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !is_arch(data) {
            return err("ARCH: bad magic");
        }
        let n = u32le(data, 4)? as usize;
        let table = n
            .checked_mul(8)
            .and_then(|t| t.checked_add(8))
            .filter(|&t| t <= data.len())
            .ok_or_else(|| crate::ArchiveError(format!("ARCH: count {n} does not fit")))?;
        let mut pos = table;
        let mut slots = Vec::with_capacity(n);
        for i in 0..n {
            let off = u32le(data, 8 + 4 * i)? as usize;
            let size = u32le(data, 8 + 4 * n + 4 * i)? as usize;
            if off == 0 && size == 0 {
                slots.push(Slot::Empty);
                continue;
            }
            if off != align(pos, 4) {
                return err(format!(
                    "ARCH: member {i} at {off:#x}, expected {:#x}",
                    align(pos, 4)
                ));
            }
            if data[pos..off].iter().any(|&b| b != 0) || off + size > data.len() {
                return err(format!("ARCH: member {i} padding or extent"));
            }
            slots.push(Slot::Data(data[off..off + size].to_vec()));
            pos = off + size;
        }
        if data.len() != align(pos, 4) || data[pos..].iter().any(|&b| b != 0) {
            return err(format!(
                "ARCH: {} bytes after the last member",
                data.len() - pos
            ));
        }
        Ok(Self { slots })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let n = self.slots.len();
        let mut head = Vec::with_capacity(8 + 8 * n);
        head.extend_from_slice(MAGIC);
        head.extend_from_slice(&(n as u32).to_le_bytes());
        let mut offs = Vec::with_capacity(n);
        let mut sizes = Vec::with_capacity(n);
        let mut body = Vec::new();
        let base = 8 + 8 * n;
        for s in &self.slots {
            match s {
                Slot::Empty => {
                    offs.push(0u32);
                    sizes.push(0u32);
                }
                Slot::Data(d) => {
                    body.resize(align(base + body.len(), 4) - base, 0);
                    offs.push((base + body.len()) as u32);
                    sizes.push(d.len() as u32);
                    body.extend_from_slice(d);
                }
            }
        }
        body.resize(align(base + body.len(), 4) - base, 0);
        for v in offs.iter().chain(&sizes) {
            head.extend_from_slice(&v.to_le_bytes());
        }
        head.extend_from_slice(&body);
        head
    }

    pub fn members(&self) -> Vec<Member> {
        let n = self.slots.len();
        let mut pos = 8 + 8 * n;
        let mut out = Vec::new();
        for (i, s) in self.slots.iter().enumerate() {
            if let Slot::Data(d) = s {
                let off = align(pos, 4);
                out.push(Member {
                    index: i,
                    name: None,
                    offset: off,
                    stored: d.clone(),
                    codec: None,
                });
                pos = off + d.len();
            }
        }
        out
    }
}

impl IndexedArch {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !is_arch(data) || data.len() < 0x28 {
            return err("ARCH: bad magic");
        }
        let n = u32le(data, 4)? as usize;
        let o_ent = u32le(data, 0xC)? as usize;
        let o_data = u32le(data, 0x14)? as usize;
        if u32le(data, 8)? != 0x20 || u32le(data, 0x24)? as usize != n || n > 0xFFFF {
            return err("ARCH: not the indexed layout");
        }
        let spec = FixedRecordTableSpec::new(
            16,
            o_ent,
            0xFFFF,
            Some(IntFieldSpec::u32_le(8)),
            SizeMode::Stored(IntFieldSpec::u32_le(0)),
            TableTermination::Counted(n),
        )
        .with_offset_base(OffsetBase::Fixed(o_data as u64))
        .with_key_field(IntFieldSpec::u32_le(4))
        .with_name_pool(NamePoolSpec::new(
            IntFieldSpec::u16_le(12),
            OffsetBase::Fixed(0x20),
            NameEncoding::NulTerminated,
            4096,
        ));
        let rows = spec
            .parse_with(data, TableParseOptions::new().with_count(n))
            .map_err(|e| crate::ArchiveError(format!("ARCH: {e}")))?;
        let mut entries = Vec::with_capacity(n);
        for row in rows {
            let name = row
                .name
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(|&b| b as char)
                .collect();
            let flag = data[row.record_offset + 14] as i8;
            let stored = row
                .payload(data)
                .ok_or_else(|| {
                    crate::ArchiveError(format!("ARCH: member {} past the end", row.index))
                })?
                .to_vec();
            entries.push(IndexedEntry {
                name,
                stored,
                unpacked: row.key.unwrap_or(0) as u32,
                flag,
            });
        }
        let a = Self { entries };
        if a.to_bytes() != data {
            return err("ARCH: indexed layout differs from the canonical writer");
        }
        Ok(a)
    }

    fn sections(&self) -> (Vec<u8>, Vec<u16>) {
        let n = self.entries.len();
        let mut nb = Vec::new();
        nb.extend_from_slice(&[0; 4]);
        nb.extend_from_slice(&(n as u32).to_le_bytes());
        let mut noffs = Vec::with_capacity(n);
        for e in &self.entries {
            noffs.push(nb.len() as u16);
            nb.extend(e.name.chars().map(|c| c as u8));
            nb.push(0);
        }
        nb.resize(align(nb.len(), 16), 0);
        let sz = nb.len() as u32;
        nb[..4].copy_from_slice(&sz.to_le_bytes());
        (nb, noffs)
    }

    fn data_offset(&self) -> usize {
        let n = self.entries.len();
        let (nb, _) = self.sections();
        0x20 + nb.len() + align(16 * n, 16) + align(4 * n, 16)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let n = self.entries.len();
        let (nb, noffs) = self.sections();
        let o_ent = 0x20 + nb.len();
        let o_idx = o_ent + align(16 * n, 16);
        let o_data = o_idx + align(4 * n, 16);
        let mut v = Vec::new();
        v.extend_from_slice(MAGIC);
        for x in [n, 0x20, o_ent, o_idx, o_data, 0, 0] {
            v.extend_from_slice(&(x as u32).to_le_bytes());
        }
        v.extend_from_slice(&nb);
        let mut data = Vec::new();
        for (e, no) in self.entries.iter().zip(&noffs) {
            let off = data.len();
            data.extend_from_slice(&e.stored);
            data.resize(align(data.len(), 16), 0);
            v.extend_from_slice(&(e.stored.len() as u32).to_le_bytes());
            v.extend_from_slice(&e.unpacked.to_le_bytes());
            v.extend_from_slice(&(off as u32).to_le_bytes());
            v.extend_from_slice(&no.to_le_bytes());
            v.push(e.flag as u8);
            v.push(0);
        }
        v.resize(o_idx, 0);
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| self.entries[a].name.cmp(&self.entries[b].name));
        for i in order {
            v.extend_from_slice(&(i as u16).to_le_bytes());
            v.extend_from_slice(&noffs[i].to_le_bytes());
        }
        v.resize(o_data, 0);
        v.extend_from_slice(&data);
        v
    }

    pub fn members(&self) -> Vec<Member> {
        let base = self.data_offset();
        let mut off = 0;
        self.entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let m = Member {
                    index: i,
                    name: Some(e.name.clone()),
                    offset: base + off,
                    stored: e.stored.clone(),
                    codec: (e.flag == 1).then_some("bpe"),
                };
                off = align(off + e.stored.len(), 16);
                m
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::prelude::*;

    #[test]
    fn empty_flat_archive() {
        let b = b"ARCH\0\0\0\0";
        let a = Arch::parse(b).unwrap();
        assert_eq!(a, Arch::Flat(FlatArch { slots: Vec::new() }));
        assert_eq!(a.to_bytes(), b);
        assert!(Arch::parse(b"ARCH\0\0\0\0\0\0\0\0").is_err());
    }

    #[test]
    fn flat_round_trip() {
        let a = FlatArch {
            slots: vec![
                Slot::Data(b"abc".to_vec()),
                Slot::Empty,
                Slot::Data(b"defgh".to_vec()),
            ],
        };
        let b = a.to_bytes();
        assert_eq!(b.len() % 4, 0);
        let p = Arch::parse(&b).unwrap();
        assert_eq!(p, Arch::Flat(a));
        assert_eq!(p.members()[1].offset, 8 + 24 + 4);
    }

    #[test]
    fn indexed_round_trip() {
        let a = IndexedArch {
            entries: vec![
                IndexedEntry {
                    name: "b.NCGR".into(),
                    stored: bpe::encode_stored(b"hello", 5000),
                    unpacked: 5,
                    flag: 1,
                },
                IndexedEntry {
                    name: "a.NCLR".into(),
                    stored: b"raw".to_vec(),
                    unpacked: 3,
                    flag: 0,
                },
            ],
        };
        let b = a.to_bytes();
        let p = Arch::parse(&b).unwrap();
        assert_eq!(p.layout(), "indexed");
        let m = p.members();
        assert_eq!(decode_member(&m[0]).unwrap(), b"hello");
        assert_eq!(&b[m[1].offset..m[1].offset + 3], b"raw");
    }
}
