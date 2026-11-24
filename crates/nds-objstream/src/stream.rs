//! The engine's unaligned little-endian stream: a bounds-checked reader and its writer.

use crate::{ObjError, Result};

pub(crate) struct Reader<'a> {
    d: &'a [u8],
    pub(crate) pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(d: &'a [u8]) -> Self {
        Self { d, pos: 0 }
    }

    pub(crate) fn bytes(&mut self, n: usize, what: &'static str) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.d.len())
            .ok_or(ObjError::Truncated {
                what,
                need: self.pos.saturating_add(n),
                have: self.d.len(),
            })?;
        let s = &self.d[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    pub(crate) fn u8(&mut self, what: &'static str) -> Result<u8> {
        Ok(self.bytes(1, what)?[0])
    }

    pub(crate) fn u16(&mut self, what: &'static str) -> Result<u16> {
        let b = self.bytes(2, what)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub(crate) fn i16(&mut self, what: &'static str) -> Result<i16> {
        Ok(self.u16(what)? as i16)
    }

    pub(crate) fn u32(&mut self, what: &'static str) -> Result<u32> {
        let b = self.bytes(4, what)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// A `u32` count that must leave room for `count * min_item` more bytes.
    pub(crate) fn count(&mut self, min_item: usize, what: &'static str) -> Result<usize> {
        let n = self.u32(what)? as usize;
        let left = self.d.len() - self.pos;
        if n.saturating_mul(min_item.max(1)) > left && min_item > 0 {
            return Err(ObjError::Truncated {
                what,
                need: self.pos.saturating_add(n.saturating_mul(min_item)),
                have: self.d.len(),
            });
        }
        Ok(n)
    }

    /// A `u32`-length string, stored without a terminator.
    pub(crate) fn string(&mut self, what: &'static str) -> Result<Vec<u8>> {
        let n = self.u32(what)? as usize;
        Ok(self.bytes(n, what)?.to_vec())
    }

    pub(crate) fn magic(&mut self, m: &[u8; 4]) -> Result<()> {
        if self.d.get(..4) != Some(&m[..]) {
            return Err(ObjError::BadMagic);
        }
        self.pos = 4;
        Ok(())
    }

    pub(crate) fn finish(&self) -> Result<()> {
        if self.pos != self.d.len() {
            return Err(ObjError::Trailing {
                at: self.pos,
                len: self.d.len() - self.pos,
            });
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Writer(pub(crate) Vec<u8>);

impl Writer {
    pub(crate) fn bytes(&mut self, b: &[u8]) {
        self.0.extend_from_slice(b);
    }
    pub(crate) fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    pub(crate) fn u16(&mut self, v: u16) {
        self.bytes(&v.to_le_bytes());
    }
    pub(crate) fn i16(&mut self, v: i16) {
        self.bytes(&v.to_le_bytes());
    }
    pub(crate) fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }
    pub(crate) fn len(&mut self, n: usize) {
        self.u32(n as u32);
    }
    pub(crate) fn string(&mut self, s: &[u8]) {
        self.len(s.len());
        self.bytes(s);
    }
}
