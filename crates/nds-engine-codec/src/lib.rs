//! Compression wrappers that DS game engines put in front of their files, as read by
//! the engines' own loaders (each module cites the routine its grammar comes from).
//!
//! Every wrapper has a strict `parse` that refuses anything but one complete stream of
//! the declared size, a `decode`, and an encoder; `encode` is the canonical re-wrap,
//! and the corpus tests record how often it reproduces the shipped bytes.
#![forbid(unsafe_code)]

use std::fmt;

pub mod asba;
pub mod bpe;
pub mod catalog;
pub mod layer;
pub mod lmp;
pub mod lzo1;
pub mod pack;
pub mod rle;
pub mod xap_lz;

/// Largest decoded size accepted.
pub const MAX_OUTPUT: usize = 16 * 1024 * 1024;

/// A stream that is not a well-formed instance of its wrapper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodecError(pub String);

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CodecError {}

pub type Result<T> = std::result::Result<T, CodecError>;

pub(crate) fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(CodecError(msg.into()))
}

pub(crate) fn u32le(b: &[u8], off: usize) -> Option<u32> {
    b.get(off..off + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
}
