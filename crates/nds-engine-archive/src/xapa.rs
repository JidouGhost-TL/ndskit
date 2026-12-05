//! `XapA` archives: tagged members, optionally named, each stored or LZSS-coded.
//!
//! From the engine's reader: it checks the magic word, reads byte 3 of entry `i`'s tag
//! (`'0'` copies the stored bytes, `'2'` runs the member LZSS decoder, see
//! `nds_engine_codec::xap_lz`), and looks members up by name by scanning the
//! NUL-terminated names from the name-table offset when that is non-zero.
//!
//! | offset | size | field                                              |
//! |--------|------|----------------------------------------------------|
//! | 0x0    | 4    | magic `"XapA"`                                     |
//! | 0x4    | 2    | member count `n`                                   |
//! | 0x6    | 2    | alignment, always 4                                |
//! | 0x8    | 4    | name-table offset (0 = no names)                   |
//! | 0xC    | 4    | first member offset                                |
//! | 0x10   | 16·n | entries: tag[4], u32 stored, u32 decoded, u32 offset |
//!
//! Names (when present) follow the entries, `n` NUL-terminated strings; the header is
//! zero-padded to 4 bytes; members follow contiguously in entry order, each
//! zero-padded to 4 bytes, and the file ends with the last one's padding.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{align, err, u16le, u32le, Member, Result};
use formatkit_layout::{
    FixedRecordTableSpec, IntFieldSpec, SizeMode, TableParseOptions, TableTermination,
};
use nds_engine_codec::xap_lz;

pub const MAGIC: &[u8; 4] = b"XapA";

const XAPA_SPEC: FixedRecordTableSpec = FixedRecordTableSpec::new(
    16,
    0x10,
    u16::MAX as usize,
    Some(IntFieldSpec::u32_le(12)),
    SizeMode::Stored(IntFieldSpec::u32_le(4)),
    TableTermination::Counted(0),
)
.with_key_field(IntFieldSpec::u32_le(8));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XapEntry {
    /// The 4-byte tag; byte 3 is the codec (`'0'` stored, `'2'` LZSS).
    pub tag: [u8; 4],
    pub stored: Vec<u8>,
    pub decoded_size: u32,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Xapa {
    pub named: bool,
    pub entries: Vec<XapEntry>,
}

pub fn is_xapa(data: &[u8]) -> bool {
    data.len() >= 0x10 && data.starts_with(MAGIC)
}

/// Decoded bytes of one entry.
pub fn decode_entry(e: &XapEntry) -> Result<Vec<u8>> {
    match e.tag[3] {
        b'0' if e.stored.len() == e.decoded_size as usize => Ok(e.stored.clone()),
        b'0' => err("XapA: stored member size differs from its decoded size"),
        b'2' => xap_lz::decode_member(&e.stored, e.decoded_size as usize)
            .map_err(|x| crate::ArchiveError(x.0)),
        c => err(format!("XapA: member codec {:?}", c as char)),
    }
}

/// Decoded bytes of an extracted member.
pub fn decode_member(m: &Member, decoded_size: u32) -> Result<Vec<u8>> {
    match m.codec {
        None => Ok(m.stored.clone()),
        Some(_) => xap_lz::decode_member(&m.stored, decoded_size as usize)
            .map_err(|x| crate::ArchiveError(x.0)),
    }
}

impl Xapa {
    /// Strict parse: the canonical layout, and every member decodes to its size.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !is_xapa(data) {
            return err("XapA: bad magic");
        }
        let n = u16le(data, 4)? as usize;
        if u16le(data, 6)? != 4 {
            return err("XapA: alignment field is not 4");
        }
        let names_off = u32le(data, 8)? as usize;
        let mut names: Vec<Option<String>> = vec![None; n];
        if names_off != 0 {
            let mut p = names_off;
            for slot in names.iter_mut() {
                let end = data
                    .get(p..)
                    .and_then(|s| s.iter().position(|&b| b == 0))
                    .ok_or_else(|| crate::ArchiveError("XapA: name unterminated".into()))?;
                *slot = Some(data[p..p + end].iter().map(|&b| b as char).collect());
                p += end + 1;
            }
        }
        let rows = XAPA_SPEC
            .parse_with(data, TableParseOptions::new().with_count(n))
            .map_err(|e| crate::ArchiveError(format!("XapA: {e}")))?;
        let mut entries = Vec::with_capacity(n);
        for (row, name) in rows.into_iter().zip(names) {
            let tag: [u8; 4] = data[row.record_offset..row.record_offset + 4]
                .try_into()
                .unwrap();
            let decoded_size = row.key.unwrap_or(0) as u32;
            let stored = row
                .payload(data)
                .ok_or_else(|| {
                    crate::ArchiveError(format!("XapA: member {} past the end", row.index))
                })?
                .to_vec();
            let x = XapEntry {
                tag,
                stored,
                decoded_size,
                name,
            };
            decode_entry(&x)?;
            entries.push(x);
        }
        let a = Self {
            named: names_off != 0,
            entries,
        };
        if a.layout().0 != data {
            return err("XapA: layout differs from the canonical writer");
        }
        Ok(a)
    }

    fn layout(&self) -> (Vec<u8>, Vec<usize>) {
        let n = self.entries.len();
        let mut names = Vec::new();
        if self.named {
            for e in &self.entries {
                names.extend(e.name.as_deref().unwrap_or("").chars().map(|c| c as u8));
                names.push(0);
            }
        }
        let names_off = if self.named { 0x10 + 16 * n } else { 0 };
        let first = align(0x10 + 16 * n + names.len(), 4);
        let mut v = MAGIC.to_vec();
        v.extend_from_slice(&(n as u16).to_le_bytes());
        v.extend_from_slice(&4u16.to_le_bytes());
        v.extend_from_slice(&(names_off as u32).to_le_bytes());
        v.extend_from_slice(&(first as u32).to_le_bytes());
        let mut cur = first;
        let mut offs = Vec::with_capacity(n);
        for e in &self.entries {
            v.extend_from_slice(&e.tag);
            v.extend_from_slice(&(e.stored.len() as u32).to_le_bytes());
            v.extend_from_slice(&e.decoded_size.to_le_bytes());
            v.extend_from_slice(&(cur as u32).to_le_bytes());
            offs.push(cur);
            cur = align(cur + e.stored.len(), 4);
        }
        v.extend_from_slice(&names);
        v.resize(first, 0);
        for e in &self.entries {
            v.extend_from_slice(&e.stored);
            v.resize(align(v.len(), 4), 0);
        }
        (v, offs)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.layout().0
    }

    /// Members with their offsets; a name falls back to the tag when the archive has
    /// no names.
    pub fn members(&self) -> Vec<Member> {
        let offs = self.layout().1;
        self.entries
            .iter()
            .zip(offs)
            .enumerate()
            .map(|(i, (e, o))| Member {
                index: i,
                name: e.name.clone(),
                offset: o,
                stored: e.stored.clone(),
                codec: (e.tag[3] == b'2').then_some("xap-lz"),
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
    fn round_trip() {
        let body = b"RLCN palette palette palette".to_vec();
        let a = Xapa {
            named: true,
            entries: vec![
                XapEntry {
                    tag: *b"LCN2",
                    stored: xap_lz::encode_member(&body),
                    decoded_size: body.len() as u32,
                    name: Some("a.nclr".into()),
                },
                XapEntry {
                    tag: *b"DMY0",
                    stored: b"abc".to_vec(),
                    decoded_size: 3,
                    name: Some("b".into()),
                },
            ],
        };
        let b = a.to_bytes();
        let p = Xapa::parse(&b).unwrap();
        assert_eq!(p, a);
        let m = p.members();
        assert_eq!(decode_entry(&p.entries[0]).unwrap(), body);
        assert_eq!(&b[m[1].offset..m[1].offset + 3], b"abc");
    }
}
