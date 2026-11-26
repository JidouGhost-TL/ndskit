//! Offset-addressed reading and writing of a bank payload.
//!
//! Every G2D bank is a pointer graph: the bank header holds offsets to arrays, and the
//! arrays hold offsets to further arrays. The parser reads each structure through a
//! [`Reader`] that delegates claimed-range tracking to
//! [`formatkit_layout::offset_graph::ClaimedReader`]; whatever no structure claimed
//! (alignment padding, unreferenced records) is kept as [`Gap`]s so the writer can
//! rebuild the payload byte for byte on a [`Canvas`] backed by
//! [`formatkit_layout::offset_graph::PlacementCanvas`].
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Error as CoreError;
use formatkit_layout::offset_graph::{
    checked_element, checked_offset, ClaimedReader, OverlapPolicy, PlacementCanvas, UnclaimedGap,
};

use crate::{Error, Result};

/// Bytes inside a bank payload that no typed structure claimed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    /// Offset from the start of the bank payload.
    pub offset: u32,
    pub bytes: Vec<u8>,
}

fn map_err(err: CoreError, what: &'static str, at: usize, len: usize, size: usize) -> Error {
    match err.leaf() {
        CoreError::ResourceLimit { .. } => Error::Limit {
            what: "field reads (overlapping records)",
            value: size,
        },
        CoreError::Truncated { .. } if at.checked_add(len).is_none() => Error::Offset {
            what,
            offset: at as u32,
        },
        _ => Error::OutOfBounds {
            what,
            offset: at,
            len,
            size,
        },
    }
}

/// Bounds-checked reader over a bank payload that tracks claimed bytes.
pub(crate) struct Reader<'a>(ClaimedReader<'a>);

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self(ClaimedReader::new(data))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn bytes(&mut self, what: &'static str, at: usize, len: usize) -> Result<&'a [u8]> {
        let size = self.0.len();
        self.0
            .bytes(what, at, len)
            .map_err(|e| map_err(e, what, at, len, size))
    }

    pub fn u16(&mut self, what: &'static str, at: usize) -> Result<u16> {
        let size = self.0.len();
        self.0
            .u16_le(what, at)
            .map_err(|e| map_err(e, what, at, 2, size))
    }

    pub fn i16(&mut self, what: &'static str, at: usize) -> Result<i16> {
        let size = self.0.len();
        self.0
            .i16_le(what, at)
            .map_err(|e| map_err(e, what, at, 2, size))
    }

    pub fn u32(&mut self, what: &'static str, at: usize) -> Result<u32> {
        let size = self.0.len();
        self.0
            .u32_le(what, at)
            .map_err(|e| map_err(e, what, at, 4, size))
    }

    pub fn i32(&mut self, what: &'static str, at: usize) -> Result<i32> {
        let size = self.0.len();
        self.0
            .i32_le(what, at)
            .map_err(|e| map_err(e, what, at, 4, size))
    }

    /// Unclaimed byte runs.
    pub fn gaps(&self) -> Vec<Gap> {
        self.0
            .gaps()
            .into_iter()
            .map(|g| Gap {
                offset: g.offset as u32,
                bytes: g.bytes,
            })
            .collect()
    }
}

/// Fixed-size output buffer that structures are placed onto at absolute offsets.
pub(crate) struct Canvas(PlacementCanvas);

impl Canvas {
    pub fn new(len: usize) -> Self {
        Self(PlacementCanvas::new(len, 0, OverlapPolicy::Overwrite))
    }

    pub fn put(&mut self, what: &'static str, at: usize, bytes: &[u8]) -> Result<()> {
        let size = self.0.len();
        self.0
            .put(what, at, bytes)
            .map_err(|e| map_err(e, what, at, bytes.len(), size))
    }

    pub fn u16(&mut self, what: &'static str, at: usize, v: u16) -> Result<()> {
        let size = self.0.len();
        self.0
            .put_u16_le(what, at, v)
            .map_err(|e| map_err(e, what, at, 2, size))
    }

    pub fn u32(&mut self, what: &'static str, at: usize, v: u32) -> Result<()> {
        let size = self.0.len();
        self.0
            .put_u32_le(what, at, v)
            .map_err(|e| map_err(e, what, at, 4, size))
    }

    pub fn gaps(&mut self, gaps: &[Gap]) -> Result<()> {
        for g in gaps {
            self.put("gap", g.offset as usize, &g.bytes)?;
        }
        Ok(())
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0.into_bytes()
    }
}

/// `base + off` as `usize`, checked.
pub(crate) fn at(what: &'static str, base: usize, off: u32) -> Result<usize> {
    checked_offset(what, base, u64::from(off)).map_err(|_| Error::Offset { what, offset: off })
}

/// `base + index * stride`, checked.
pub(crate) fn elem(what: &'static str, base: usize, index: usize, stride: usize) -> Result<usize> {
    checked_element(what, base, index, stride).map_err(|_| Error::Offset {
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
    UnclaimedGap::fill(from, to, byte)
        .map(|g| Gap {
            offset: g.offset as u32,
            bytes: g.bytes,
        })
        .into_iter()
        .collect()
}
