//! `LINK` block archives (one engine's `.g2dr` and `.all` packs).
//!
//! The loader reads the header, then for member `i` takes the block number and the size
//! from the table; a zero size leaves the member unloaded, otherwise it allocates the
//! size and reads that many bytes from `block * block_size`:
//!
//! | offset   | size | field                                  |
//! |----------|------|----------------------------------------|
//! | 0x0      | 4    | magic `"LINK"`                         |
//! | 0x4      | 4    | member count `n`                       |
//! | 0x8      | 4    | block size (0x200; 1 and 4 also occur) |
//! | 0xC      | 4    | zero                                   |
//! | 0x10     | 8·n  | per member: u32 block, u32 size        |
//!
//! Members start on block boundaries after the table. The writer places each member
//! `size / block_size + 1` blocks after the previous one (an empty member still takes a
//! block), so the bytes between members are kept as stored rather than rebuilt.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{err, u32le, Member, Result};

/// The magic.
pub const MAGIC: &[u8; 4] = b"LINK";

const HEADER: usize = 0x10;

/// One table row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// Block number of the member's first byte.
    pub block: u32,
    /// Member size in bytes (0 = no member).
    pub size: u32,
}

/// A `LINK` archive: the table and every byte after it, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub block_size: u32,
    /// The word at 0xC.
    pub reserved: u32,
    pub entries: Vec<Entry>,
    /// The file from the end of the table on (members, block padding, trailing blocks).
    pub body: Vec<u8>,
}

/// Whether `data` starts with the magic.
pub fn is_link(data: &[u8]) -> bool {
    data.len() >= HEADER && data.starts_with(MAGIC)
}

impl Link {
    /// Strict parse: a nonzero block size, the table inside the file, and every
    /// non-empty member inside the file, after the table.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !is_link(data) {
            return err("LINK: bad magic");
        }
        let n = u32le(data, 4)? as usize;
        let block_size = u32le(data, 8)?;
        let reserved = u32le(data, 0xC)?;
        if block_size == 0 {
            return err("LINK: block size 0");
        }
        let table_end = n
            .checked_mul(8)
            .and_then(|t| t.checked_add(HEADER))
            .filter(|&t| t <= data.len())
            .ok_or_else(|| crate::ArchiveError(format!("LINK: count {n} does not fit")))?;
        let mut entries = Vec::with_capacity(n);
        for i in 0..n {
            let e = Entry {
                block: u32le(data, HEADER + 8 * i)?,
                size: u32le(data, HEADER + 8 * i + 4)?,
            };
            if e.size != 0 {
                let start = e.block as u64 * block_size as u64;
                let end = start + e.size as u64;
                if start < table_end as u64 || end > data.len() as u64 {
                    return err(format!(
                        "LINK: member {i} at {start:#x}+{:#x} outside the file",
                        e.size
                    ));
                }
            }
            entries.push(e);
        }
        Ok(Self {
            block_size,
            reserved,
            entries,
            body: data[table_end..].to_vec(),
        })
    }

    pub fn layout(&self) -> &'static str {
        "blocks"
    }

    fn table_end(&self) -> usize {
        HEADER + 8 * self.entries.len()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.table_end() + self.body.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.block_size.to_le_bytes());
        out.extend_from_slice(&self.reserved.to_le_bytes());
        for e in &self.entries {
            out.extend_from_slice(&e.block.to_le_bytes());
            out.extend_from_slice(&e.size.to_le_bytes());
        }
        out.extend_from_slice(&self.body);
        out
    }

    /// The non-empty members with their offsets in the file (rows that do not fall
    /// inside the body, which [`Link::parse`] rejects, are left out).
    pub fn members(&self) -> Vec<Member> {
        let base = self.table_end();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.size != 0)
            .filter_map(|(index, e)| {
                let offset = (e.block as usize).checked_mul(self.block_size as usize)?;
                let at = offset.checked_sub(base)?;
                let stored = self.body.get(at..at.checked_add(e.size as usize)?)?;
                Some(Member {
                    index,
                    name: None,
                    offset,
                    stored: stored.to_vec(),
                    codec: None,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::prelude::*;

    fn file(bs: u32, rows: &[(u32, u32)], len: usize) -> Vec<u8> {
        let mut v = MAGIC.to_vec();
        v.extend_from_slice(&(rows.len() as u32).to_le_bytes());
        v.extend_from_slice(&bs.to_le_bytes());
        v.extend_from_slice(&0u32.to_le_bytes());
        for (b, s) in rows {
            v.extend_from_slice(&b.to_le_bytes());
            v.extend_from_slice(&s.to_le_bytes());
        }
        v.resize(len, 0);
        v
    }

    #[test]
    fn members_and_round_trip() {
        let mut d = file(0x20, &[(1, 0), (2, 5), (3, 0)], 0x80);
        d[0x40..0x45].copy_from_slice(b"hello");
        let a = Link::parse(&d).unwrap();
        assert_eq!(a.to_bytes(), d);
        let m = a.members();
        assert_eq!(m.len(), 1);
        assert_eq!(
            (m[0].index, m[0].offset, &m[0].stored[..]),
            (1, 0x40, &b"hello"[..])
        );
    }

    #[test]
    fn rejects_out_of_range_members() {
        // inside the table
        assert!(Link::parse(&file(4, &[(1, 4)], 0x40)).is_err());
        // past the end
        assert!(Link::parse(&file(0x20, &[(1, 0x40)], 0x40)).is_err());
        // zero block size
        assert!(Link::parse(&file(0, &[], 0x10)).is_err());
    }
}
