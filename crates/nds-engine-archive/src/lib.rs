//! Archive containers that DS game engines keep their files in, as read by the engines'
//! own loaders (each module cites the routine its layout comes from).
//!
//! Every archive has a strict `parse` that accepts only the layout the engine's writer
//! produces (offsets, alignment and padding included), so `to_bytes` of a parsed
//! archive reproduces the file byte for byte, and a `build` from members gives the same
//! layout.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(all(test, not(feature = "std")))]
extern crate std;

/// `alloc` names the `std` prelude would otherwise provide.
#[allow(unused_imports)]
mod prelude {
    pub(crate) use alloc::borrow::ToOwned;
    pub(crate) use alloc::boxed::Box;
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
}
#[allow(unused_imports)]
use prelude::*;

use core::fmt;

pub mod arch;
pub mod bnxl;
pub mod catalog;
pub mod cellref;
pub mod kaph;
pub mod link;
pub mod rev;
pub mod smd;
pub mod soundlist;
pub mod spotdata;
pub mod swdl;
pub mod xapa;

/// A file that is not a well-formed instance of its archive layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveError(pub String);

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::error::Error for ArchiveError {}

pub type Result<T> = core::result::Result<T, ArchiveError>;

pub(crate) fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(ArchiveError(msg.into()))
}

pub(crate) fn u32le(b: &[u8], off: usize) -> Result<u32> {
    b.get(off..off + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| ArchiveError(format!("read past the end at {off:#x}")))
}

pub(crate) fn u16le(b: &[u8], off: usize) -> Result<u16> {
    b.get(off..off + 2)
        .map(|s| u16::from_le_bytes(s.try_into().unwrap()))
        .ok_or_else(|| ArchiveError(format!("read past the end at {off:#x}")))
}

pub(crate) fn align(x: usize, a: usize) -> usize {
    x.div_ceil(a) * a
}

/// One extracted member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Index in the archive's table.
    pub index: usize,
    /// Stored name, when the layout has names.
    pub name: Option<String>,
    /// Offset of the stored bytes in the archive file.
    pub offset: usize,
    /// Stored bytes.
    pub stored: Vec<u8>,
    /// Codec applied to the stored bytes (`None` = stored as is).
    pub codec: Option<&'static str>,
}
