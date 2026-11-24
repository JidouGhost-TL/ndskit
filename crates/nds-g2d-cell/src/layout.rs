//! Offset-addressed reading and writing of a bank payload.
//!
//! Every G2D bank is a pointer graph: the bank header holds offsets to arrays, and the
//! arrays hold offsets to further arrays. The parser reads each structure through a
//! [`Reader`] that records which bytes a typed structure claimed; whatever no
//! structure claimed (alignment padding, unreferenced records) is kept as [`Gap`]s so
//! the writer can rebuild the payload byte for byte by placing every structure back
//! at its recorded offset on a [`Canvas`] and filling the gaps.

use crate::{Error, Result};

/// Bytes inside a bank payload that no typed structure claimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    /// Offset from the start of the bank payload.
    pub offset: u32,
    pub bytes: Vec<u8>,
}

/// Bounds-checked reader over a bank payload that tracks claimed bytes.
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    claimed: Vec<bool>,
    /// Field reads left. Records may share bytes (frames sharing content), so a hostile
    /// file could make small counts fan out; reads are capped relative to the size.
    budget: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            claimed: vec![false; data.len()],
            budget: data.len().saturating_mul(16).saturating_add(1 << 16),
        }
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn bytes(&mut self, what: &'static str, at: usize, len: usize) -> Result<&'a [u8]> {
        self.budget = self.budget.checked_sub(1).ok_or(Error::Limit {
            what: "field reads (overlapping records)",
            value: self.data.len(),
        })?;
        let start = at;
        let end = start.checked_add(len).ok_or(Error::Offset {
            what,
            offset: at as u32,
        })?;
        if end > self.data.len() {
            return Err(Error::OutOfBounds {
                what,
                offset: start,
                len,
                size: self.data.len(),
            });
        }
        self.claimed[start..end].iter_mut().for_each(|c| *c = true);
        Ok(&self.data[start..end])
    }

    pub fn u16(&mut self, what: &'static str, at: usize) -> Result<u16> {
        let b = self.bytes(what, at, 2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn i16(&mut self, what: &'static str, at: usize) -> Result<i16> {
        Ok(self.u16(what, at)? as i16)
    }

    pub fn u32(&mut self, what: &'static str, at: usize) -> Result<u32> {
        let b = self.bytes(what, at, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn i32(&mut self, what: &'static str, at: usize) -> Result<i32> {
        Ok(self.u32(what, at)? as i32)
    }

    /// Unclaimed byte runs.
    pub fn gaps(&self) -> Vec<Gap> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.data.len() {
            if self.claimed[i] {
                i += 1;
                continue;
            }
            let s = i;
            while i < self.data.len() && !self.claimed[i] {
                i += 1;
            }
            out.push(Gap {
                offset: s as u32,
                bytes: self.data[s..i].to_vec(),
            });
        }
        out
    }
}

/// Fixed-size output buffer that structures are placed onto at absolute offsets.
pub(crate) struct Canvas {
    pub buf: Vec<u8>,
}

impl Canvas {
    pub fn new(len: usize) -> Self {
        Self { buf: vec![0; len] }
    }

    pub fn put(&mut self, what: &'static str, at: usize, bytes: &[u8]) -> Result<()> {
        let end = at.checked_add(bytes.len()).ok_or(Error::Offset {
            what,
            offset: at as u32,
        })?;
        if end > self.buf.len() {
            return Err(Error::OutOfBounds {
                what,
                offset: at,
                len: bytes.len(),
                size: self.buf.len(),
            });
        }
        self.buf[at..end].copy_from_slice(bytes);
        Ok(())
    }

    pub fn u16(&mut self, what: &'static str, at: usize, v: u16) -> Result<()> {
        self.put(what, at, &v.to_le_bytes())
    }

    pub fn u32(&mut self, what: &'static str, at: usize, v: u32) -> Result<()> {
        self.put(what, at, &v.to_le_bytes())
    }

    pub fn gaps(&mut self, gaps: &[Gap]) -> Result<()> {
        for g in gaps {
            self.put("gap", g.offset as usize, &g.bytes)?;
        }
        Ok(())
    }
}

/// `base + off` as `usize`, checked.
pub(crate) fn at(what: &'static str, base: usize, off: u32) -> Result<usize> {
    base.checked_add(off as usize)
        .ok_or(Error::Offset { what, offset: off })
}

/// `base + index * stride`, checked.
pub(crate) fn elem(what: &'static str, base: usize, index: usize, stride: usize) -> Result<usize> {
    index
        .checked_mul(stride)
        .and_then(|o| base.checked_add(o))
        .ok_or(Error::Offset {
            what,
            offset: base as u32,
        })
}

/// Round up to a multiple of 4.
pub(crate) fn align4(v: usize) -> usize {
    (v + 3) & !3
}

/// Padding `[from, to)` filled with `byte`, as a gap list.
pub(crate) fn pad_gap(from: usize, to: usize, byte: u8) -> Vec<Gap> {
    if to > from {
        vec![Gap {
            offset: from as u32,
            bytes: vec![byte; to - from],
        }]
    } else {
        Vec::new()
    }
}
