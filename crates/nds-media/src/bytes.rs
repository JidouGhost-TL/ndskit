//! Bounds-checked little/big-endian readers shared by the parsers.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Endian;

use crate::MediaError;

pub(crate) fn need(d: &[u8], off: usize, len: usize, what: &'static str) -> Result<(), MediaError> {
    formatkit_core::bytes_at(d, off, len)
        .map(|_| ())
        .map_err(|_| MediaError::Truncated {
            what,
            need: off.saturating_add(len),
            have: d.len(),
        })
}

pub(crate) fn le16(d: &[u8], o: usize) -> u16 {
    formatkit_core::u16_at(d, o).expect("caller checked bounds")
}
pub(crate) fn le32(d: &[u8], o: usize) -> u32 {
    formatkit_core::u32_at(d, o).expect("caller checked bounds")
}
pub(crate) fn le64(d: &[u8], o: usize) -> u64 {
    formatkit_core::u64_at(d, o).expect("caller checked bounds")
}
pub(crate) fn be16(d: &[u8], o: usize) -> u16 {
    formatkit_core::u16_at_endian(d, o, Endian::Big).expect("caller checked bounds")
}
pub(crate) fn be32(d: &[u8], o: usize) -> u32 {
    formatkit_core::u32_at_endian(d, o, Endian::Big).expect("caller checked bounds")
}

pub(crate) fn put16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}
pub(crate) fn put32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}
pub(crate) fn put16be(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_be_bytes());
}
pub(crate) fn put32be(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_be_bytes());
}

pub(crate) fn bad(msg: impl Into<String>) -> MediaError {
    MediaError::Invalid(msg.into())
}
