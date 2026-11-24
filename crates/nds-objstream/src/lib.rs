//! Serialized-stream 2D objects whose four-character signatures are stored byte-reversed.
//!
//! One engine family writes its 2D resources through a little-endian byte stream with no
//! alignment: every integer is read at whatever offset the previous field ended, strings
//! are a `u32` length followed by that many bytes (no terminator), and lists are a `u32`
//! count followed by the items. The signature is the class tag written as a little-endian
//! `u32`, so `AOBJ` appears in the file as `JBOA`.
//!
//! | Module | Stored signature | Class | Typical extension |
//! |---|---|---|---|
//! | [`aobj`] | `JBOA` | sprite animation object (OAM parts per frame) | `.aap` |
//! | [`tbls`] | `SLBT` | tile bank (character data, optionally LZ77-compressed) | `.atb` |
//! | [`bmp`] | `" PMB"` | bitmap (LZ77-compressed 8-bit indices, palette by name) | none |
//!
//! Layouts come from the readers in a decompiled retail program of this engine (the
//! stream-reader calls listed in each module) and, where a module says so, from the
//! corpus for a revision no decompiled program reads. Every parser is strict: each read
//! must be in bounds, count identities are checked, and the whole file must be consumed.
//! Every model writes back byte-identically.
//!
//! The same stream engine stores its 3D resources (palettes `TTLP`, textures `TXET`, …)
//! the same way; those classes are not read here.
#![forbid(unsafe_code)]

use std::fmt;

pub mod aobj;
pub mod bmp;
mod stream;
pub mod tbls;

pub use aobj::Aobj;
pub use bmp::Bmp;
pub use tbls::Tbls;

/// Errors from the parsers in this crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjError {
    /// The file does not start with the class signature.
    BadMagic,
    /// A read ran past the end of the file.
    Truncated {
        what: &'static str,
        need: usize,
        have: usize,
    },
    /// Bytes remain after the last field.
    Trailing { at: usize, len: usize },
    /// A field contradicts another one.
    Invalid(String),
}

impl fmt::Display for ObjError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ObjError::BadMagic => f.write_str("not this format"),
            ObjError::Truncated { what, need, have } => {
                write!(f, "{what}: need {need} bytes, have {have}")
            }
            ObjError::Trailing { at, len } => write!(f, "{len} bytes left over at 0x{at:x}"),
            ObjError::Invalid(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for ObjError {}

pub type Result<T> = std::result::Result<T, ObjError>;

/// Which class a stored signature names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Aobj,
    Tbls,
    Bmp,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Aobj, Kind::Tbls, Kind::Bmp];

    /// The four bytes at the start of the file.
    pub fn stored_magic(self) -> &'static [u8; 4] {
        match self {
            Kind::Aobj => b"JBOA",
            Kind::Tbls => b"SLBT",
            Kind::Bmp => b" PMB",
        }
    }

    /// The class tag as the engine spells it (the stored signature reversed).
    pub fn name(self) -> &'static str {
        match self {
            Kind::Aobj => "AOBJ",
            Kind::Tbls => "TBLS",
            Kind::Bmp => "BMP",
        }
    }
}

/// The class whose signature `data` starts with.
pub fn probe(data: &[u8]) -> Option<Kind> {
    Kind::ALL
        .into_iter()
        .find(|k| data.get(..4) == Some(&k.stored_magic()[..]))
}

/// Any object of this family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Object {
    Aobj(Aobj),
    Tbls(Tbls),
    Bmp(Bmp),
}

impl Object {
    /// `Ok(None)` when `data` carries none of the signatures.
    pub fn parse(data: &[u8]) -> Result<Option<Object>> {
        Ok(match probe(data) {
            None => None,
            Some(Kind::Aobj) => Some(Object::Aobj(Aobj::parse(data)?)),
            Some(Kind::Tbls) => Some(Object::Tbls(Tbls::parse(data)?)),
            Some(Kind::Bmp) => Some(Object::Bmp(Bmp::parse(data)?)),
        })
    }

    pub fn kind(&self) -> Kind {
        match self {
            Object::Aobj(_) => Kind::Aobj,
            Object::Tbls(_) => Kind::Tbls,
            Object::Bmp(_) => Kind::Bmp,
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Object::Aobj(o) => o.to_bytes(),
            Object::Tbls(o) => o.to_bytes(),
            Object::Bmp(o) => o.to_bytes(),
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Object::Aobj(o) => o.to_json(),
            Object::Tbls(o) => o.to_json(),
            Object::Bmp(o) => o.to_json(),
        }
    }
}

/// Bytes of a stored string as text: printable ASCII stays, anything else is `\xNN`.
pub fn lossy(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len());
    for &c in b {
        if (0x20..0x7f).contains(&c) {
            s.push(c as char);
        } else {
            s.push_str(&format!("\\x{c:02x}"));
        }
    }
    s
}

/// Decode one tagged (`0x10` LZ77) stream that must expand to exactly `size` bytes and
/// fill `stream` completely.
pub(crate) fn unlz(stream: &[u8], size: usize, what: &str) -> Result<Vec<u8>> {
    let out = nds_compress::decode(stream, size.max(1))
        .map_err(|e| ObjError::Invalid(format!("{what}: {e}")))?;
    if out.bytes.len() != size {
        return Err(ObjError::Invalid(format!(
            "{what}: expands to {} bytes, header says {size}",
            out.bytes.len()
        )));
    }
    // A stream may end with up to 3 bytes of zero alignment.
    let tail = &stream[out.consumed.min(stream.len())..];
    if tail.len() >= 4 || tail.iter().any(|&b| b != 0) {
        return Err(ObjError::Invalid(format!(
            "{what}: {} bytes after the compressed stream",
            tail.len()
        )));
    }
    Ok(out.bytes)
}
