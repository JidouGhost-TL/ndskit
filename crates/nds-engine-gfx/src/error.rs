//! The crate's error type.
#[allow(unused_imports)]
use crate::prelude::*;

use core::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The bytes do not start with this format's signature.
    BadMagic,
    /// Input ended before `what` was complete.
    Truncated {
        what: &'static str,
        need: usize,
        have: usize,
    },
    /// A field holds a value the reader does not accept.
    Field { what: &'static str, value: u64 },
    /// Bytes left over where the layout ends.
    Trailing { what: &'static str, len: usize },
    /// A payload does not decode (bad code stream, size mismatch, ...).
    Decode(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::BadMagic => write!(f, "not this format"),
            Error::Truncated { what, need, have } => {
                write!(f, "{what}: truncated (need {need} bytes, have {have})")
            }
            Error::Field { what, value } => write!(f, "{what}: unsupported value {value:#x}"),
            Error::Trailing { what, len } => write!(f, "{what}: {len} unexpected trailing bytes"),
            Error::Decode(s) => write!(f, "{s}"),
        }
    }
}

impl core::error::Error for Error {}

pub type Result<T> = core::result::Result<T, Error>;

pub(crate) fn field(what: &'static str, value: impl Into<u64>) -> Error {
    Error::Field {
        what,
        value: value.into(),
    }
}
