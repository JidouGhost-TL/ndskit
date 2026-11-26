//! Errors and bounded little-endian reads shared by every format in the crate.
#[allow(unused_imports)]
use crate::prelude::*;

use core::fmt;

/// Data that does not follow the format rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SndError {
    /// The NITRO-System framing is broken.
    Framing(nds_nitro::NitroError),
    /// Fewer bytes than the structure being read.
    Truncated {
        what: &'static str,
        offset: usize,
        need: usize,
    },
    /// A field holds a value the format does not allow.
    InvalidField {
        what: &'static str,
        offset: usize,
        value: u64,
    },
    /// Structure that cannot be represented (overlap, bad nesting, unknown opcode...).
    Malformed(String),
    /// A count or size above the crate's safety ceiling.
    ResourceLimit { what: &'static str, value: u64 },
}

impl fmt::Display for SndError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Framing(e) => write!(f, "framing: {e}"),
            Self::Truncated { what, offset, need } => {
                write!(f, "{what} at {offset:#x}: needs {need} bytes past the end")
            }
            Self::InvalidField {
                what,
                offset,
                value,
            } => write!(f, "{what} at {offset:#x}: invalid value {value:#x}"),
            Self::Malformed(s) => write!(f, "{s}"),
            Self::ResourceLimit { what, value } => write!(f, "{what} {value} exceeds the limit"),
        }
    }
}

impl core::error::Error for SndError {}

impl From<nds_nitro::NitroError> for SndError {
    fn from(e: nds_nitro::NitroError) -> Self {
        Self::Framing(e)
    }
}

pub type Result<T> = core::result::Result<T, SndError>;

/// Ceiling on any table count read from a file.
pub const MAX_COUNT: u32 = 1 << 20;

pub(crate) fn slice<'a>(
    b: &'a [u8],
    off: usize,
    len: usize,
    what: &'static str,
) -> Result<&'a [u8]> {
    off.checked_add(len)
        .and_then(|end| b.get(off..end))
        .ok_or(SndError::Truncated {
            what,
            offset: off,
            need: len,
        })
}

pub(crate) fn u8_at(b: &[u8], off: usize, what: &'static str) -> Result<u8> {
    Ok(slice(b, off, 1, what)?[0])
}

pub(crate) fn u16_at(b: &[u8], off: usize, what: &'static str) -> Result<u16> {
    let s = slice(b, off, 2, what)?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

pub(crate) fn u32_at(b: &[u8], off: usize, what: &'static str) -> Result<u32> {
    let s = slice(b, off, 4, what)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

pub(crate) fn count_at(b: &[u8], off: usize, what: &'static str) -> Result<u32> {
    let n = u32_at(b, off, what)?;
    if n > MAX_COUNT {
        return Err(SndError::ResourceLimit {
            what,
            value: n.into(),
        });
    }
    Ok(n)
}

pub(crate) fn align_up(v: usize, a: usize) -> usize {
    v.div_ceil(a) * a
}

pub(crate) fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub(crate) fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub(crate) fn set_u32(out: &mut [u8], off: usize, v: u32) {
    out[off..off + 4].copy_from_slice(&v.to_le_bytes());
}

pub(crate) fn to_u32(v: usize, what: &'static str) -> Result<u32> {
    u32::try_from(v).map_err(|_| SndError::ResourceLimit {
        what,
        value: v as u64,
    })
}
