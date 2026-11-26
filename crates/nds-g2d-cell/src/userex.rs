//! Library extension data reached through a bank's `pExtendedData`: one
//! `NNSG2dUserExDataBlock` (`blkTypeID`, `blkSize`) followed by its body.
//! `UCAT` carries `NNSG2dUserExCellAttrBank` (cells and multi-cells), `UAAT` carries
//! `NNSG2dUserExAnimAttrBank` (BinaryFormat §3.2.6, §4.2.4, §7.2.2; g2dcvtr `-oua`).
//!
//! Offsets inside an attribute bank (`pCellAttrArray`, `pAttr`, `pAnmSeqAttrArray`,
//! `pAnmFrmAttrArray`) are relative to the attribute bank, i.e. just after the 8-byte
//! extension block header.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::layout::{at, elem, Canvas, Reader};
use crate::{Error, Result, MAX_COUNT};

/// `NNSG2dUserExCellAttrBank`: `numAttribute` `u32` values per cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellAttrBank {
    pub num_attribute: u16,
    /// `pCellAttrArray`.
    pub array_offset: u32,
    /// Per cell: `(pAttr offset, values)`.
    pub cells: Vec<(u32, Vec<u32>)>,
}

/// `NNSG2dUserExAnimFrameAttr`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimFrameAttr {
    /// `pAttr`.
    pub offset: u32,
    pub values: Vec<u32>,
}

/// `NNSG2dUserExAnimSequenceAttr`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimSequenceAttr {
    pub pad16: u16,
    /// `pAttr`.
    pub attr_offset: u32,
    pub values: Vec<u32>,
    /// `pAnmFrmAttrArray` (meaningless when there are no frames; kept as stored).
    pub frames_offset: u32,
    pub frames: Vec<AnimFrameAttr>,
}

/// `NNSG2dUserExAnimAttrBank`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimAttrBank {
    pub num_attribute: u16,
    /// `pAnmSeqAttrArray`.
    pub array_offset: u32,
    pub sequences: Vec<AnimSequenceAttr>,
}

/// One extension block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserExBlock {
    /// `UCAT`.
    CellAttr { block_size: u32, bank: CellAttrBank },
    /// `UAAT`.
    AnimAttr { block_size: u32, bank: AnimAttrBank },
    /// Unknown ID: `block_size` bytes including the 8-byte header.
    Other {
        id: [u8; 4],
        block_size: u32,
        body: Vec<u8>,
    },
}

const UCAT: [u8; 4] = *b"TACU";
const UAAT: [u8; 4] = *b"TAAU";

fn values(r: &mut Reader, base: usize, off: u32, n: usize) -> Result<Vec<u32>> {
    let p = at("attribute values", base, off)?;
    (0..n)
        .map(|i| r.u32("attribute value", elem("attribute value", p, i, 4)?))
        .collect()
}

impl UserExBlock {
    /// Parse the block at `pos` (bank-relative).
    pub(crate) fn parse(r: &mut Reader, pos: usize) -> Result<Self> {
        let id: [u8; 4] = r.bytes("extension block id", pos, 4)?.try_into().unwrap();
        let block_size = r.u32("extension block size", pos + 4)?;
        let base = pos + 8;
        match id {
            UCAT => {
                let n = r.u16("UCAT numCells", base)? as usize;
                let na = r.u16("UCAT numAttribute", base + 2)?;
                let array_offset = r.u32("UCAT pCellAttrArray", base + 4)?;
                let arr = at("UCAT array", base, array_offset)?;
                let mut cells = Vec::with_capacity(n);
                for i in 0..n {
                    let p = r.u32("UCAT pAttr", elem("UCAT pAttr", arr, i, 4)?)?;
                    cells.push((p, values(r, base, p, na as usize)?));
                }
                Ok(Self::CellAttr {
                    block_size,
                    bank: CellAttrBank {
                        num_attribute: na,
                        array_offset,
                        cells,
                    },
                })
            }
            UAAT => {
                let n = r.u16("UAAT numSequences", base)? as usize;
                let na = r.u16("UAAT numAttribute", base + 2)? as usize;
                let array_offset = r.u32("UAAT pAnmSeqAttrArray", base + 4)?;
                let arr = at("UAAT array", base, array_offset)?;
                let mut sequences = Vec::with_capacity(n);
                for i in 0..n {
                    let s = elem("UAAT sequence", arr, i, 12)?;
                    let nf = r.u16("UAAT numFrames", s)? as usize;
                    let pad16 = r.u16("UAAT pad16", s + 2)?;
                    let attr_offset = r.u32("UAAT pAttr", s + 4)?;
                    let frames_offset = r.u32("UAAT pAnmFrmAttrArray", s + 8)?;
                    let vals = values(r, base, attr_offset, na)?;
                    let fa = at("UAAT frame array", base, frames_offset)?;
                    let mut frames = Vec::with_capacity(nf);
                    for j in 0..nf {
                        let offset = r.u32("UAAT frame pAttr", elem("UAAT frame", fa, j, 4)?)?;
                        frames.push(AnimFrameAttr {
                            offset,
                            values: values(r, base, offset, na)?,
                        });
                    }
                    sequences.push(AnimSequenceAttr {
                        pad16,
                        attr_offset,
                        values: vals,
                        frames_offset,
                        frames,
                    });
                }
                Ok(Self::AnimAttr {
                    block_size,
                    bank: AnimAttrBank {
                        num_attribute: na as u16,
                        array_offset,
                        sequences,
                    },
                })
            }
            _ => {
                let len = (block_size as usize).checked_sub(8).ok_or(Error::Invalid {
                    what: "extension block size",
                    value: block_size,
                })?;
                if len > r.len() {
                    return Err(Error::Limit {
                        what: "extension block size",
                        value: len,
                    });
                }
                let body = r.bytes("extension block body", base, len)?.to_vec();
                Ok(Self::Other {
                    id: [id[3], id[2], id[1], id[0]],
                    block_size,
                    body,
                })
            }
        }
    }

    pub(crate) fn write(&self, c: &mut Canvas, pos: usize) -> Result<()> {
        let base = pos + 8;
        match self {
            Self::CellAttr { block_size, bank } => {
                c.put("UCAT id", pos, &UCAT)?;
                c.u32("UCAT size", pos + 4, *block_size)?;
                c.u16("UCAT numCells", base, bank.cells.len() as u16)?;
                c.u16("UCAT numAttribute", base + 2, bank.num_attribute)?;
                c.u32("UCAT pCellAttrArray", base + 4, bank.array_offset)?;
                let arr = at("UCAT array", base, bank.array_offset)?;
                for (i, (p, vals)) in bank.cells.iter().enumerate() {
                    c.u32("UCAT pAttr", elem("UCAT pAttr", arr, i, 4)?, *p)?;
                    put_values(c, base, *p, vals)?;
                }
            }
            Self::AnimAttr { block_size, bank } => {
                c.put("UAAT id", pos, &UAAT)?;
                c.u32("UAAT size", pos + 4, *block_size)?;
                c.u16("UAAT numSequences", base, bank.sequences.len() as u16)?;
                c.u16("UAAT numAttribute", base + 2, bank.num_attribute)?;
                c.u32("UAAT pAnmSeqAttrArray", base + 4, bank.array_offset)?;
                let arr = at("UAAT array", base, bank.array_offset)?;
                for (i, s) in bank.sequences.iter().enumerate() {
                    let e = elem("UAAT sequence", arr, i, 12)?;
                    c.u16("UAAT numFrames", e, s.frames.len() as u16)?;
                    c.u16("UAAT pad16", e + 2, s.pad16)?;
                    c.u32("UAAT pAttr", e + 4, s.attr_offset)?;
                    c.u32("UAAT pAnmFrmAttrArray", e + 8, s.frames_offset)?;
                    put_values(c, base, s.attr_offset, &s.values)?;
                    let fa = at("UAAT frame array", base, s.frames_offset)?;
                    for (j, f) in s.frames.iter().enumerate() {
                        c.u32("UAAT frame pAttr", elem("UAAT frame", fa, j, 4)?, f.offset)?;
                        put_values(c, base, f.offset, &f.values)?;
                    }
                }
            }
            Self::Other {
                id,
                block_size,
                body,
            } => {
                c.put("extension id", pos, &[id[3], id[2], id[1], id[0]])?;
                c.u32("extension size", pos + 4, *block_size)?;
                c.put("extension body", base, body)?;
            }
        }
        Ok(())
    }

    /// Bytes this block occupies when packed in converter order, and rewrite its
    /// offsets to that order.
    pub(crate) fn relayout(&mut self) -> usize {
        match self {
            Self::CellAttr { block_size, bank } => {
                let n = bank.cells.len();
                let na = bank.num_attribute as usize;
                bank.array_offset = 8;
                let mut p = 8 + 4 * n;
                for (o, v) in bank.cells.iter_mut() {
                    *o = p as u32;
                    v.resize(na, 0);
                    p += 4 * na;
                }
                *block_size = (8 + p) as u32;
                8 + p
            }
            Self::AnimAttr { block_size, bank } => {
                let na = bank.num_attribute as usize;
                bank.array_offset = 8;
                let mut p = 8 + 12 * bank.sequences.len();
                for s in bank.sequences.iter_mut() {
                    s.frames_offset = p as u32;
                    p += 4 * s.frames.len();
                }
                for s in bank.sequences.iter_mut() {
                    s.attr_offset = p as u32;
                    s.values.resize(na, 0);
                    p += 4 * na;
                }
                for s in bank.sequences.iter_mut() {
                    for f in s.frames.iter_mut() {
                        f.offset = p as u32;
                        f.values.resize(na, 0);
                        p += 4 * na;
                    }
                }
                *block_size = (8 + p) as u32;
                8 + p
            }
            Self::Other {
                body, block_size, ..
            } => {
                *block_size = (8 + body.len()) as u32;
                8 + body.len()
            }
        }
    }
}

fn put_values(c: &mut Canvas, base: usize, off: u32, vals: &[u32]) -> Result<()> {
    let p = at("attribute values", base, off)?;
    for (k, v) in vals.iter().enumerate() {
        c.u32("attribute value", elem("attribute value", p, k, 4)?, *v)?;
    }
    Ok(())
}

pub(crate) fn check_count(what: &'static str, n: usize) -> Result<()> {
    if n > MAX_COUNT {
        return Err(Error::Limit { what, value: n });
    }
    Ok(())
}
