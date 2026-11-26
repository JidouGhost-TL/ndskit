//! `LABL` name label block.
//!
//! BinaryFormat names `LABL` (`NNS_G2D_BLKSIG_NAMELABEL`) as a common optional block and
//! g2dcvtr's `-lbl` option documents that labels correspond one-to-one, in order, with
//! animation sequences (or cells, multi-cells). Its byte layout is not described; the
//! layout here is what every corpus sample shows: a `u32` offset per label (relative to
//! the start of the string area), then the NUL-terminated strings packed in order, then
//! fewer than four bytes of tail. Blocks that do not fit that reading are kept as bytes.
#[allow(unused_imports)]
use crate::prelude::*;

/// A `LABL` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabelBlock {
    /// Labels in order (bytes without the NUL; usually ASCII), plus the tail bytes after
    /// the last string.
    Names { names: Vec<Vec<u8>>, tail: Vec<u8> },
    /// A block that does not fit the packed reading.
    Raw(Vec<u8>),
}

fn try_count(p: &[u8], k: usize) -> Option<(Vec<Vec<u8>>, Vec<u8>)> {
    let area = p.get(4 * k..)?;
    let mut names = Vec::with_capacity(k);
    let mut pos = 0usize;
    for i in 0..k {
        let o = u32::from_le_bytes(p[4 * i..4 * i + 4].try_into().ok()?) as usize;
        if o != pos {
            return None;
        }
        let len = area.get(pos..)?.iter().position(|&c| c == 0)?;
        names.push(area[pos..pos + len].to_vec());
        pos += len + 1;
    }
    let tail = &area[pos..];
    (tail.len() < 4).then(|| (names, tail.to_vec()))
}

impl LabelBlock {
    pub fn parse(p: &[u8]) -> Self {
        for k in 1..=p.len() / 5 {
            if let Some((names, tail)) = try_count(p, k) {
                return Self::Names { names, tail };
            }
        }
        Self::Raw(p.to_vec())
    }

    /// Label `i` as text (lossy).
    pub fn name(&self, i: usize) -> Option<String> {
        match self {
            Self::Names { names, .. } => names.get(i).map(|n| String::from_utf8_lossy(n).into()),
            Self::Raw(_) => None,
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::Raw(b) => b.clone(),
            Self::Names { names, tail } => {
                let mut offs = Vec::new();
                let mut area = Vec::new();
                for n in names {
                    offs.extend_from_slice(&(area.len() as u32).to_le_bytes());
                    area.extend_from_slice(n);
                    area.push(0);
                }
                offs.extend_from_slice(&area);
                offs.extend_from_slice(tail);
                offs
            }
        }
    }
}
