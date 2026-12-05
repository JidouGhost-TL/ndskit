//! A bounds-checked little-endian reader backed by `formatkit_core::Reader`.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Reader;

use crate::error::{Error, Result};

pub(crate) struct Rd<'a> {
    inner: Reader<'a>,
    what: &'static str,
}

impl<'a> Rd<'a> {
    pub fn new(data: &'a [u8], what: &'static str) -> Self {
        Self {
            inner: Reader::new(data),
            what,
        }
    }
    pub fn at(data: &'a [u8], pos: usize, what: &'static str) -> Self {
        let mut inner = Reader::new(data);
        let _ = inner.skip(pos.min(data.len()));
        Self { inner, what }
    }
    pub fn pos(&self) -> usize {
        self.inner.pos()
    }
    fn map_err(&self, n: usize) -> Error {
        Error::Truncated {
            what: self.what,
            need: n,
            have: self.inner.remaining(),
        }
    }
    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        self.inner.bytes(n).map_err(|_| self.map_err(n))
    }
    pub fn u8(&mut self) -> Result<u8> {
        self.inner.u8().map_err(|_| self.map_err(1))
    }
    pub fn u16(&mut self) -> Result<u16> {
        self.inner.u16_le().map_err(|_| self.map_err(2))
    }
    pub fn u32(&mut self) -> Result<u32> {
        self.inner.u32_le().map_err(|_| self.map_err(4))
    }
    pub fn tag(&mut self) -> Result<[u8; 4]> {
        Ok(self.take(4)?.try_into().unwrap())
    }
    pub fn rest(&mut self) -> &'a [u8] {
        let n = self.inner.remaining();
        self.inner.bytes(n).unwrap_or(&[])
    }
    pub fn remaining(&self) -> usize {
        self.inner.remaining()
    }
    pub fn end(&self) -> Result<()> {
        match self.remaining() {
            0 => Ok(()),
            len => Err(Error::Trailing {
                what: self.what,
                len,
            }),
        }
    }
}

pub(crate) fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    formatkit_core::u32_at(d, o).ok()
}
