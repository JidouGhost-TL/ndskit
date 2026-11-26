//! Located parsing and writing.
//!
//! G3D animation blocks are graphs of structures linked by offsets, with shared data
//! pools and 4-byte alignment padding between them. The typed model keeps every
//! structure's offset, so the writer places each one back where it was found on a
//! [`Canvas`] backed by [`formatkit_layout::offset_graph::PlacementCanvas`]. Parsing
//! records which bytes the typed structures cover ([`Claims`]); any uncovered byte that
//! is not zero is extracted via [`formatkit_layout::offset_graph::ClaimedReader`] and
//! kept verbatim as [`Residue`] so the write stays byte-identical even where the layout
//! has slack.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};
use formatkit_layout::offset_graph::{
    checked_offset, ClaimedReader, OverlapPolicy, PlacementCanvas,
};

/// Bounds-checked reads from a block image (opaque outside this crate).
pub struct Bytes<'a> {
    pub(crate) data: &'a [u8],
}

impl<'a> Bytes<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    pub(crate) fn slice(&self, offset: usize, len: usize) -> Result<&'a [u8]> {
        let end = offset.checked_add(len).ok_or(Error::Truncated {
            offset,
            needed: len,
            available: 0,
        })?;
        self.data.get(offset..end).ok_or(Error::Truncated {
            offset,
            needed: len,
            available: self.data.len().saturating_sub(offset),
        })
    }

    pub(crate) fn u8(&self, o: usize) -> Result<u8> {
        Ok(self.slice(o, 1)?[0])
    }

    pub(crate) fn u16(&self, o: usize) -> Result<u16> {
        let b = self.slice(o, 2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub(crate) fn u32(&self, o: usize) -> Result<u32> {
        let b = self.slice(o, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub(crate) fn i32(&self, o: usize) -> Result<i32> {
        Ok(self.u32(o)? as i32)
    }
}

/// Byte ranges covered by typed structures during a parse (opaque outside this crate).
#[derive(Debug, Default)]
pub struct Claims {
    ranges: Vec<(usize, usize)>,
}

impl Claims {
    pub(crate) fn claim(&mut self, offset: usize, len: usize) {
        if len > 0 {
            self.ranges.push((offset, offset + len));
        }
    }

    /// The non-zero bytes of `data` outside every claimed range, as runs.
    pub(crate) fn residue(self, data: &[u8]) -> Residue {
        let mut reader = ClaimedReader::with_read_limit(data, u64::MAX);
        for (s, e) in self.ranges {
            let s = s.min(data.len());
            let e = e.min(data.len());
            if e > s {
                let _ = reader.claim("record", s, e - s);
            }
        }
        let mut runs = Vec::new();
        for gap in reader.gaps() {
            let mut i = 0;
            while i < gap.bytes.len() {
                if gap.bytes[i] == 0 {
                    i += 1;
                    continue;
                }
                let s = i;
                while i < gap.bytes.len() && gap.bytes[i] != 0 {
                    i += 1;
                }
                runs.push(((gap.offset + s) as u32, gap.bytes[s..i].to_vec()));
            }
        }
        Residue { runs }
    }
}

/// Non-zero bytes no typed structure accounts for, kept so writes are exact.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Residue {
    /// `(offset, bytes)` runs, offsets relative to the block start.
    pub runs: Vec<(u32, Vec<u8>)>,
}

impl Residue {
    /// Total residue bytes.
    pub fn len(&self) -> usize {
        self.runs.iter().map(|(_, b)| b.len()).sum()
    }

    /// True when the typed model covers every non-zero byte.
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }
}

/// A fixed-size output image that structures are written into at their offsets
/// (opaque outside this crate).
pub struct Canvas(PlacementCanvas);

impl Canvas {
    pub(crate) fn new(len: usize) -> Self {
        Self(PlacementCanvas::new(len, 0, OverlapPolicy::Overwrite))
    }

    pub(crate) fn put(&mut self, offset: usize, bytes: &[u8]) -> Result<()> {
        let len = self.0.len();
        self.0.put("block write", offset, bytes).map_err(|_| {
            Error::Malformed(format!(
                "write of {} bytes at {offset:#x} exceeds block of {len:#x}",
                bytes.len(),
            ))
        })
    }

    pub(crate) fn u8(&mut self, o: usize, v: u8) -> Result<()> {
        self.put(o, &[v])
    }

    pub(crate) fn u16(&mut self, o: usize, v: u16) -> Result<()> {
        self.put(o, &v.to_le_bytes())
    }

    pub(crate) fn u32(&mut self, o: usize, v: u32) -> Result<()> {
        self.put(o, &v.to_le_bytes())
    }

    pub(crate) fn residue(&mut self, r: &Residue) -> Result<()> {
        for (o, b) in &r.runs {
            self.put(*o as usize, b)?;
        }
        Ok(())
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.0.into_bytes()
    }
}

/// `offset + len`, both untrusted.
pub(crate) fn end_of(offset: usize, len: usize) -> Result<usize> {
    checked_offset("offset", offset, len as u64)
        .map_err(|_| Error::Malformed(format!("offset {offset:#x} + {len:#x} overflows")))
}

/// `count * size` with an explicit ceiling against the containing block.
pub(crate) fn array_len(
    count: usize,
    size: usize,
    limit: usize,
    what: &'static str,
) -> Result<usize> {
    let n = count.checked_mul(size).ok_or(Error::ResourceLimit {
        resource: what,
        requested: u64::MAX,
        limit: limit as u64,
    })?;
    if n > limit {
        return Err(Error::ResourceLimit {
            resource: what,
            requested: n as u64,
            limit: limit as u64,
        });
    }
    Ok(n)
}
