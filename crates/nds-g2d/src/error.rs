#[allow(unused_imports)]
use crate::prelude::*;
use core::fmt;

use nds_nitro::{NitroError, Signature};

/// A G2D file or block that does not follow the binary format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum G2dError {
    /// The NITRO-System framing is invalid.
    Nitro(NitroError),
    /// The file signature is not one this crate parses as the requested type.
    Signature(Signature),
    /// A required block is absent.
    MissingBlock(&'static str),
    /// A block that may appear once appears again.
    DuplicateBlock(&'static str),
    /// A block payload is shorter than its fixed structure.
    Truncated {
        what: &'static str,
        need: usize,
        have: usize,
    },
    /// A field holds a value the format does not allow.
    Field { what: &'static str, value: u64 },
    /// An export was asked for something the data cannot provide.
    Render(String),
}

impl fmt::Display for G2dError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nitro(e) => write!(f, "{e}"),
            Self::Signature(s) => write!(f, "unexpected file signature {s:?}"),
            Self::MissingBlock(b) => write!(f, "required block {b} is missing"),
            Self::DuplicateBlock(b) => write!(f, "block {b} appears more than once"),
            Self::Truncated { what, need, have } => {
                write!(f, "{what}: need {need} bytes, have {have}")
            }
            Self::Field { what, value } => write!(f, "{what} has invalid value {value:#x}"),
            Self::Render(m) => write!(f, "render: {m}"),
        }
    }
}

impl core::error::Error for G2dError {}

impl From<NitroError> for G2dError {
    fn from(e: NitroError) -> Self {
        Self::Nitro(e)
    }
}

pub type Result<T> = core::result::Result<T, G2dError>;

pub(crate) fn u16_at(b: &[u8], o: usize) -> u16 {
    formatkit_core::u16_at(b, o).expect("caller checked bounds")
}

pub(crate) fn u32_at(b: &[u8], o: usize) -> u32 {
    formatkit_core::u32_at(b, o).expect("caller checked bounds")
}

pub(crate) fn need(what: &'static str, b: &[u8], n: usize) -> Result<()> {
    formatkit_core::bytes_at(b, 0, n)
        .map(|_| ())
        .map_err(|_| G2dError::Truncated {
            what,
            need: n,
            have: b.len(),
        })
}
