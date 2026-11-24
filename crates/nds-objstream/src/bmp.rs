//! `BMP` (stored `" PMB"`): a bitmap of 8-bit palette indices.
//!
//! ## Layout
//!
//! Read by the bitmap stream constructor in the decompiled program: the shared resource
//! base reads a `u32` size and that many bytes into a 4-byte-rounded buffer, then the
//! bitmap reads two 16-bit values (object +0x1e, +0x20) and a `u32`-length palette name
//! (an empty name selects a default palette).
//!
//! ```text
//! " PMB"
//! u32  payload size
//! payload               an LZ77 (tag 0x10) stream in every corpus file
//! i16  width            revision `Sized` only
//! i16  height           revision `Sized` only
//! str  palette name     (u32 length + bytes)
//! ```
//!
//! The decompiled program reads the `Sized` revision. Files of an earlier revision in the
//! corpus have no dimensions (inferred from the corpus). The parser keeps the revision
//! whose grammar consumes the file exactly and rejects a file both would read.
//!
//! The payload expands to one byte per pixel in most files (`width * height` bytes);
//! the stream is decoded for export and checked, but kept verbatim for writing.

use serde_json::{json, Value};

use crate::stream::{Reader, Writer};
use crate::{lossy, unlz, ObjError, Result};

const MAGIC: &[u8; 4] = b" PMB";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Revision {
    /// No dimensions (corpus only).
    Plain,
    /// Width and height after the payload (the decompiled reader).
    Sized,
}

impl Revision {
    pub fn name(self) -> &'static str {
        match self {
            Revision::Plain => "plain",
            Revision::Sized => "sized",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bmp {
    pub revision: Revision,
    pub payload: Vec<u8>,
    /// Width and height ([`Revision::Sized`] only).
    pub size: Option<(i16, i16)>,
    pub palette: Vec<u8>,
}

fn read(data: &[u8], revision: Revision) -> Result<Bmp> {
    let mut r = Reader::new(data);
    r.magic(MAGIC)?;
    let n = r.u32("payload size")? as usize;
    let payload = r.bytes(n, "payload")?.to_vec();
    let size = match revision {
        Revision::Plain => None,
        Revision::Sized => Some((r.i16("width")?, r.i16("height")?)),
    };
    let palette = r.string("palette name")?;
    r.finish()?;
    Ok(Bmp {
        revision,
        payload,
        size,
        palette,
    })
}

impl Bmp {
    pub fn parse(data: &[u8]) -> Result<Bmp> {
        match (read(data, Revision::Plain), read(data, Revision::Sized)) {
            (Ok(_), Ok(_)) => Err(ObjError::Invalid(
                "BMP: both revisions read the file; revision is ambiguous".into(),
            )),
            (Ok(b), Err(_)) | (Err(_), Ok(b)) => Ok(b),
            (Err(_), Err(e)) => Err(e),
        }
    }

    /// Size the payload's stream header declares, when it is a tagged LZ77 stream.
    pub fn declared_size(&self) -> Option<usize> {
        match self.payload.get(..4) {
            Some([0x10, a, b, c]) => Some(u32::from_le_bytes([*a, *b, *c, 0]) as usize),
            _ => None,
        }
    }

    /// The decoded pixel indices.
    pub fn pixels(&self) -> Result<Vec<u8>> {
        let n = self
            .declared_size()
            .ok_or_else(|| ObjError::Invalid("BMP: payload is not an LZ77 stream".into()))?;
        if n == 0 {
            // An empty stream: the header and zero padding only.
            if self.payload.len() <= 8 && self.payload[4..].iter().all(|&b| b == 0) {
                return Ok(Vec::new());
            }
            return Err(ObjError::Invalid(
                "BMP: empty stream with data after it".into(),
            ));
        }
        unlz(&self.payload, n, "BMP payload")
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.bytes(MAGIC);
        w.len(self.payload.len());
        w.bytes(&self.payload);
        if let Some((x, y)) = self.size {
            w.i16(x);
            w.i16(y);
        }
        w.string(&self.palette);
        w.0
    }

    pub fn to_json(&self) -> Value {
        json!({
            "class": "BMP",
            "revision": self.revision.name(),
            "width": self.size.map(|s| s.0),
            "height": self.size.map(|s| s.1),
            "stored_bytes": self.payload.len(),
            "pixel_bytes": self.declared_size(),
            "palette": lossy(&self.palette),
        })
    }
}
