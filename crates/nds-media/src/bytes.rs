//! Bounds-checked little/big-endian readers shared by the parsers.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::MediaError;

pub(crate) fn need(d: &[u8], off: usize, len: usize, what: &'static str) -> Result<(), MediaError> {
    match off.checked_add(len) {
        Some(end) if end <= d.len() => Ok(()),
        _ => Err(MediaError::Truncated {
            what,
            need: off.saturating_add(len),
            have: d.len(),
        }),
    }
}

pub(crate) fn le16(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}
pub(crate) fn le32(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}
pub(crate) fn le64(d: &[u8], o: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&d[o..o + 8]);
    u64::from_le_bytes(b)
}
pub(crate) fn be16(d: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([d[o], d[o + 1]])
}
pub(crate) fn be32(d: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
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
