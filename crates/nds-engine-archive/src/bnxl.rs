//! Layout tables (`.bncl`, `.bnbl`, `.bnll`; file tags `JNCL`, `JNBL`, `JNLL`): the
//! cell, blend and label lists a screen layout is assembled from.
//!
//! Typed from the layout loaders in our decompiles (two engines). The loader appends
//! `.bncl`, `.bnbl` and `.bnll` to the layout name and keeps each file whole; record
//! accessors (SDK-FID matched) check `index < u16 @ +0x06` and return
//! `file + 8 + index * stride`: 8 bytes for `.bncl`, 6 for `.bnbl`, and for `.bnll` 12
//! in one engine (its label consumer reads a u32 at record `+8` as the offset of a
//! NUL-terminated UTF-16 string later in the file) and 16 in the other.
//!
//! ```text
//! 0x00 tag[4]  u16 (not read)  u16 count   records[count]  [label strings]
//! ```
//!
//! `.bncl` and `.bnbl` files end with their records (a count of 0 is an empty table).
//! A `.bnll` file may carry a string pool after its records; each record's label
//! offset (u32 at record `+12` with 16-byte records, at `+8` with 12-byte records, as
//! observed on every corpus file) is 0 or points into that pool. The reader takes
//! 16-byte records when that layout is consistent and 12-byte records otherwise.
//! Records stay opaque bytes, so the write is exact either way.

#[allow(unused_imports)]
use crate::prelude::*;

use crate::{err, u16le, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Cells,
    Blends,
    Labels,
}

impl Kind {
    pub fn from_tag(t: &[u8]) -> Option<Self> {
        Some(match t {
            b"JNCL" => Self::Cells,
            b"JNBL" => Self::Blends,
            b"JNLL" => Self::Labels,
            _ => return None,
        })
    }

    pub fn tag(self) -> &'static [u8; 4] {
        match self {
            Self::Cells => b"JNCL",
            Self::Blends => b"JNBL",
            Self::Labels => b"JNLL",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Cells => "cells",
            Self::Blends => "blends",
            Self::Labels => "labels",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutTable {
    pub kind: Kind,
    /// `u16 @ +0x04` as stored.
    pub reserved: u16,
    /// Record size: 8, 6, or 12 / 16 for labels.
    pub stride: usize,
    pub records: Vec<Vec<u8>>,
    /// Label string pool (labels only).
    pub pool: Vec<u8>,
}

impl LayoutTable {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= 8 && Kind::from_tag(&d[..4]).is_some()
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        let kind = match d.get(..4).and_then(Kind::from_tag) {
            Some(k) if d.len() >= 8 => k,
            _ => return err("not a layout table"),
        };
        let n = u16le(d, 6)? as usize;
        let fits = |stride: usize, at: Option<usize>| -> bool {
            let end = 8 + stride * n;
            if end > d.len() {
                return false;
            }
            match at {
                None => end == d.len(),
                Some(at) => {
                    (0..n).all(|k| {
                        let r = 8 + stride * k + at;
                        let o = u32::from_le_bytes(d[r..r + 4].try_into().unwrap()) as usize;
                        o == 0 || (o >= end && o < d.len())
                    }) && (end == d.len()
                        || (0..n).any(|k| {
                            let r = 8 + stride * k + at;
                            u32::from_le_bytes(d[r..r + 4].try_into().unwrap()) as usize == end
                        }))
                }
            }
        };
        let stride = match kind {
            Kind::Cells if fits(8, None) => 8,
            Kind::Blends if fits(6, None) => 6,
            Kind::Labels if fits(16, Some(12)) => 16,
            Kind::Labels if fits(12, Some(8)) => 12,
            _ => return err(format!("layout table: {n} records do not fit the file")),
        };
        let end = 8 + stride * n;
        Ok(Self {
            kind,
            reserved: u16le(d, 4)?,
            stride,
            records: d[8..end].chunks_exact(stride).map(<[u8]>::to_vec).collect(),
            pool: d[end..].to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        if self.records.len() > 0xFFFF || self.records.iter().any(|r| r.len() != self.stride) {
            return err("layout table: records do not match the stride");
        }
        let mut out = Vec::new();
        out.extend_from_slice(self.kind.tag());
        out.extend_from_slice(&self.reserved.to_le_bytes());
        out.extend_from_slice(&(self.records.len() as u16).to_le_bytes());
        for r in &self.records {
            out.extend_from_slice(r);
        }
        out.extend_from_slice(&self.pool);
        Ok(out)
    }

    /// The label strings of a label table (one per record, `None` for offset 0),
    /// decoded from UTF-16.
    pub fn labels(&self) -> Vec<Option<String>> {
        let at = match (self.kind, self.stride) {
            (Kind::Labels, 16) => 12,
            (Kind::Labels, 12) => 8,
            _ => return Vec::new(),
        };
        let base = 8 + self.stride * self.records.len();
        self.records
            .iter()
            .map(|r| {
                let o = u32::from_le_bytes(r[at..at + 4].try_into().unwrap()) as usize;
                let p = self.pool.get(o.checked_sub(base)?..)?;
                let units: Vec<u16> = p
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|&u| u != 0)
                    .collect();
                (o != 0).then(|| String::from_utf16_lossy(&units))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_each_kind() {
        let mk = |kind, stride, n: usize, pool: Vec<u8>| LayoutTable {
            kind,
            reserved: 0,
            stride,
            records: (0..n).map(|i| vec![i as u8; stride]).collect(),
            pool,
        };
        let mut lab16 = mk(Kind::Labels, 16, 2, vec![b'x', 0, 0, 0]);
        lab16.records[0][12..16].copy_from_slice(&0u32.to_le_bytes());
        lab16.records[1][12..16].copy_from_slice(&40u32.to_le_bytes());
        for t in [
            mk(Kind::Cells, 8, 3, vec![]),
            mk(Kind::Blends, 6, 2, vec![]),
            lab16,
        ] {
            let d = t.to_bytes().unwrap();
            assert_eq!(LayoutTable::parse(&d).unwrap(), t);
        }
        let mut lab = mk(Kind::Labels, 12, 1, vec![b'A', 0, b'b', 0, 0, 0]);
        lab.records[0][8..12].copy_from_slice(&20u32.to_le_bytes());
        let d = lab.to_bytes().unwrap();
        let p = LayoutTable::parse(&d).unwrap();
        assert_eq!(p, lab);
        assert_eq!(p.labels(), vec![Some("Ab".to_string())]);
    }

    #[test]
    fn rejects_malformed() {
        let d = LayoutTable {
            kind: Kind::Cells,
            reserved: 0,
            stride: 8,
            records: vec![vec![0; 8]],
            pool: vec![],
        }
        .to_bytes()
        .unwrap();
        assert!(LayoutTable::parse(&d[..d.len() - 1]).is_err());
        let mut v = d.clone();
        v.push(0);
        assert!(LayoutTable::parse(&v).is_err());
        assert!(LayoutTable::parse(b"JNLL\0\0\x01\0").is_err());
        assert_eq!(
            LayoutTable::parse(b"JNBL\0\0\0\0").unwrap().records.len(),
            0
        );
    }
}
