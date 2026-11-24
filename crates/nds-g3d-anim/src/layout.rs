//! Located parsing and writing.
//!
//! G3D animation blocks are graphs of structures linked by offsets, with shared data
//! pools and 4-byte alignment padding between them. The typed model keeps every
//! structure's offset, so the writer places each one back where it was found. Parsing
//! records which bytes the typed structures cover ([`Claims`]); any uncovered byte that
//! is not zero is kept verbatim as [`Residue`] so the write stays byte-identical even
//! where the layout has slack. On the corpus the residue is expected to be empty: it is
//! reported by the corpus test as a measure of how much of each file the model explains.

use formatkit_core::{Error, Result};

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
    pub(crate) fn residue(mut self, data: &[u8]) -> Residue {
        self.ranges.sort_unstable();
        let mut runs = Vec::new();
        let mut pos = 0usize;
        let push_gap = |from: usize, to: usize, runs: &mut Vec<(u32, Vec<u8>)>| {
            let mut i = from;
            while i < to {
                if data[i] == 0 {
                    i += 1;
                    continue;
                }
                let s = i;
                while i < to && data[i] != 0 {
                    i += 1;
                }
                runs.push((s as u32, data[s..i].to_vec()));
            }
        };
        for &(s, e) in &self.ranges {
            let s = s.min(data.len());
            if s > pos {
                push_gap(pos, s, &mut runs);
            }
            pos = pos.max(e.min(data.len()));
        }
        push_gap(pos, data.len(), &mut runs);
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
pub struct Canvas {
    pub(crate) buf: Vec<u8>,
}

impl Canvas {
    pub(crate) fn new(len: usize) -> Self {
        Self { buf: vec![0; len] }
    }

    pub(crate) fn put(&mut self, offset: usize, bytes: &[u8]) -> Result<()> {
        let end = offset
            .checked_add(bytes.len())
            .filter(|&e| e <= self.buf.len())
            .ok_or_else(|| {
                Error::Malformed(format!(
                    "write of {} bytes at {offset:#x} exceeds block of {:#x}",
                    bytes.len(),
                    self.buf.len()
                ))
            })?;
        self.buf[offset..end].copy_from_slice(bytes);
        Ok(())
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
}

/// `offset + len`, both untrusted.
pub(crate) fn end_of(offset: usize, len: usize) -> Result<usize> {
    offset
        .checked_add(len)
        .ok_or_else(|| Error::Malformed(format!("offset {offset:#x} + {len:#x} overflows")))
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
