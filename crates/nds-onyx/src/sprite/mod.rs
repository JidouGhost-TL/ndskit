//! The engine's 2D objects: `AOBJ` sprite animations (stored `JBOA`, `.aap`), `TBLS`
//! tile banks (stored `SLBT`, `.atb`) and `BMP` bitmaps (stored `" PMB"`).
//!
//! They go through the same memory stream as the 3D objects ([`crate::Rd`]): unaligned
//! little-endian reads, `u32`-length strings, `u32`-counted lists. Each module documents
//! its layout and the decompiled reader it comes from; where a module says so, one
//! earlier revision is inferred from the corpus. Revisions carry no number in the file,
//! so a parser keeps the revision whose grammar consumes the file exactly and rejects a
//! file two revisions would both read.
#[allow(unused_imports)]
use crate::prelude::*;

use serde_json::Value;

use crate::{Error, Rd, Result, Wr};

pub mod aobj;
pub mod bmp;
pub mod tbls;

pub use aobj::Aobj;
pub use bmp::Bmp;
pub use tbls::Tbls;

/// Which 2D class a stored type code names.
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

    /// The class tag as the engine spells it (the stored code reversed).
    pub fn name(self) -> &'static str {
        match self {
            Kind::Aobj => "AOBJ",
            Kind::Tbls => "TBLS",
            Kind::Bmp => "BMP",
        }
    }
}

/// The 2D class whose type code `data` starts with.
pub fn probe(data: &[u8]) -> Option<Kind> {
    Kind::ALL
        .into_iter()
        .find(|k| data.get(..4) == Some(&k.stored_magic()[..]))
}

/// Any 2D object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sprite {
    Aobj(Aobj),
    Tbls(Tbls),
    Bmp(Bmp),
}

impl Sprite {
    /// `Ok(None)` when `data` carries none of the 2D type codes.
    pub fn parse(data: &[u8]) -> Result<Option<Sprite>> {
        Ok(match probe(data) {
            None => None,
            Some(Kind::Aobj) => Some(Sprite::Aobj(Aobj::parse(data)?)),
            Some(Kind::Tbls) => Some(Sprite::Tbls(Tbls::parse(data)?)),
            Some(Kind::Bmp) => Some(Sprite::Bmp(Bmp::parse(data)?)),
        })
    }

    pub fn kind(&self) -> Kind {
        match self {
            Sprite::Aobj(_) => Kind::Aobj,
            Sprite::Tbls(_) => Kind::Tbls,
            Sprite::Bmp(_) => Kind::Bmp,
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Sprite::Aobj(o) => o.to_bytes(),
            Sprite::Tbls(o) => o.to_bytes(),
            Sprite::Bmp(o) => o.to_bytes(),
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            Sprite::Aobj(o) => o.to_json(),
            Sprite::Tbls(o) => o.to_json(),
            Sprite::Bmp(o) => o.to_json(),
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

/// Decode one tagged LZ77 stream that must expand to exactly `size` bytes and fill
/// `stream` but for up to 3 bytes of zero alignment.
pub(crate) fn unlz(stream: &[u8], size: usize, what: &str) -> Result<Vec<u8>> {
    let out = nds_compress::decode(stream, size.max(1))
        .map_err(|e| Error::Layout(format!("{what}: {e}")))?;
    if out.bytes.len() != size {
        return Err(Error::Layout(format!(
            "{what}: expands to {} bytes, header says {size}",
            out.bytes.len()
        )));
    }
    let tail = &stream[out.consumed.min(stream.len())..];
    if tail.len() >= 4 || tail.iter().any(|&b| b != 0) {
        return Err(Error::Layout(format!(
            "{what}: {} bytes after the compressed stream",
            tail.len()
        )));
    }
    Ok(out.bytes)
}

/// The 2D readers' view of [`Rd`]: the type code check, signed reads, bounded counts.
pub(crate) struct Reader<'a> {
    r: Rd<'a>,
    what: &'static str,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(d: &'a [u8], magic: &[u8; 4], what: &'static str) -> Result<Self> {
        if d.get(..4) != Some(&magic[..]) {
            let mut s = [0u8; 4];
            s.copy_from_slice(d.get(..4).unwrap_or(b"\0\0\0\0"));
            return Err(Error::Signature(s));
        }
        Ok(Self {
            r: Rd::new(d, 4),
            what,
        })
    }
    pub(crate) fn bytes(&mut self, n: usize, what: &'static str) -> Result<&'a [u8]> {
        self.r.bytes(n, what)
    }
    pub(crate) fn u8(&mut self, what: &'static str) -> Result<u8> {
        self.r.u8(what)
    }
    pub(crate) fn u16(&mut self, what: &'static str) -> Result<u16> {
        self.r.u16(what)
    }
    pub(crate) fn i16(&mut self, what: &'static str) -> Result<i16> {
        Ok(self.r.u16(what)? as i16)
    }
    pub(crate) fn u32(&mut self, what: &'static str) -> Result<u32> {
        self.r.u32(what)
    }
    /// A `u32` count whose items (at least `min_item` bytes each) fit in the rest.
    pub(crate) fn count(&mut self, min_item: usize, what: &'static str) -> Result<usize> {
        let at = self.r.o;
        let n = self.r.u32(what)? as usize;
        if n.saturating_mul(min_item) > self.r.rest() {
            return Err(Error::Truncated {
                what,
                offset: at,
                need: n.saturating_mul(min_item),
            });
        }
        Ok(n)
    }
    /// A `u32`-length string read into a sized allocation (no length limit).
    pub(crate) fn string(&mut self, what: &'static str) -> Result<Vec<u8>> {
        self.r.blob(what)
    }
    /// A `u32`-length name read into the engine's 256-byte buffer.
    pub(crate) fn name(&mut self, what: &'static str) -> Result<Vec<u8>> {
        Ok(self.r.name(what)?.0)
    }
    pub(crate) fn finish(&self) -> Result<()> {
        self.r.end(self.what)
    }
}

/// The 2D writers' view of [`Wr`].
pub(crate) struct Writer(Wr);

impl Writer {
    pub(crate) fn new(magic: &[u8; 4]) -> Self {
        Self(Wr::tag(*magic))
    }
    pub(crate) fn bytes(&mut self, b: &[u8]) {
        self.0.bytes(b)
    }
    pub(crate) fn u8(&mut self, v: u8) {
        self.0.u8(v)
    }
    pub(crate) fn u16(&mut self, v: u16) {
        self.0.u16(v)
    }
    pub(crate) fn i16(&mut self, v: i16) {
        self.0.u16(v as u16)
    }
    pub(crate) fn u32(&mut self, v: u32) {
        self.0.u32(v)
    }
    pub(crate) fn len(&mut self, n: usize) {
        self.0.u32(n as u32)
    }
    pub(crate) fn string(&mut self, s: &[u8]) {
        self.0.blob(s)
    }
    pub(crate) fn finish(self) -> Vec<u8> {
        self.0 .0
    }
}
