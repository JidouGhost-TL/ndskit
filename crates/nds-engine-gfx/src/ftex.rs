//! `FTEX` (`.tex`, `.ftx`): two unrelated layouts that share the signature.
//!
//! **Texture**, typed from the retail loader: it reads 8 bytes, compares `FTEX`, reads
//! the rest of the 0x20-byte header, allocates `header_size + body_size`, then inflates
//! the stored bytes with zlib (flag bit 0), runs the SDK streaming LZ77 decoder (bit 2) or
//! copies them. The consumer uploads `tex_size` texels from `body + pal_size` and, with
//! flag bit 1, `pal_size` palette bytes from `body + 0`; format, width and height go to
//! the texture parameters. A texture without its own palette is drawn with a palette
//! file the program names (`team0.pal`-style raw BGR555 next to it).
//!
//! ```text
//! 0x00 'FTEX' 0x04 u32 header_size (0x20) 0x08 u32 stored_size (= len - 0x20)
//! 0x0C u32 body_size (= pal_size + tex_size) 0x10 u32 tex_size 0x14 u16 pal_size
//! 0x16 u8 flags (bit 0 zlib, bit 1 palette present, bit 2 LZ77) 0x17 u8 GX format
//! 0x18 u16 width 0x1A u16 height 0x1C u32 0; then the stored body (palette, texels;
//! texels are linear rows)
//! ```
//!
//! The stored bytes are kept as they are, so the write is exact. The streaming LZ77
//! decoder stops when its input ends and leaves the rest of the output as it was; some
//! streams end early or refer before the start of the output, and decode the same way
//! here (zero fill).
//!
//! **Archive** (`FTX0` members, `FEOC` trailer) comes from a title with no decompiled
//! reader; its layout is derived from the files alone:
//!
//! ```text
//! 'FTEX' u32 data_size u32 data_offset u32 count, 16 zero bytes,
//! count x {name[0x20], u32 0, u32 size, u8 stamp[8]}, zero to data_offset,
//! members 'FTX0' u32 padded_size (64-aligned) u32 0x40, 0x34 zero, data, zero pad,
//! 'FEOC' u32 0 u32 0x10 u32 0
//! ```
//! Member 0 is a `BIT@` index (`u32 n`, `TEXTURES`, n x {u16 w, u16 h, u32 palettes,
//! `PALETTES`, palettes x 16 BGR555}); the other n members are 4bpp linear texels.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;

use crate::error::{field, Error, Result};
use crate::rd::Rd;
use crate::texel::{decode_gx, gx_bits, words};

pub const MAGIC: &[u8; 4] = b"FTEX";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Texture {
    pub body_size: u32,
    pub tex_size: u32,
    pub pal_size: u16,
    pub flags: u8,
    pub format: u8,
    pub width: u16,
    pub height: u16,
    /// The body as stored (zlib, LZ77 or plain).
    pub stored: Vec<u8>,
}

/// How a texture body is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Plain,
    Zlib,
    Lz77,
}

/// The decoded body.
pub struct Body {
    pub palette: Vec<u8>,
    pub texels: Vec<u8>,
    /// LZ77: the stream ended before the declared size.
    pub stream_short: bool,
    /// LZ77: a copy referred before the start of the output.
    pub reference_before_start: bool,
}

impl Texture {
    pub fn codec(&self) -> Codec {
        if self.flags & 1 != 0 {
            Codec::Zlib
        } else if self.flags & 4 != 0 {
            Codec::Lz77
        } else {
            Codec::Plain
        }
    }

    pub fn has_palette(&self) -> bool {
        self.flags & 2 != 0
    }

    pub fn body(&self) -> Result<Body> {
        let size = self.body_size as usize;
        let (data, short, before) = match self.codec() {
            Codec::Plain => (self.stored.clone(), false, false),
            Codec::Zlib => {
                let d = formatkit_codec::zlib_inflate_one_with_limit(&self.stored, size)
                    .ok_or_else(|| Error::Decode("FTEX: zlib stream does not inflate".into()))?;
                if d.consumed != self.stored.len() {
                    return Err(Error::Trailing {
                        what: "FTEX zlib stream",
                        len: self.stored.len() - d.consumed,
                    });
                }
                (d.bytes, false, false)
            }
            Codec::Lz77 => streaming_lz77(&self.stored, size)?,
        };
        if data.len() != size {
            return Err(Error::Decode(format!(
                "FTEX body decodes to {} bytes, header says {size}",
                data.len()
            )));
        }
        let p = self.pal_size as usize;
        Ok(Body {
            palette: data[..p].to_vec(),
            texels: data[p..].to_vec(),
            stream_short: short,
            reference_before_start: before,
        })
    }

    /// Whether `tex_size` is larger than the texels need.
    pub fn texels_padded(&self) -> bool {
        self.tex_size as usize
            > self.width as usize * self.height as usize * gx_bits(self.format).unwrap_or(0) / 8
    }

    /// Decode with the embedded palette, or with `external` (BGR555 bytes) when the
    /// texture has none. Index 0 of the palette formats is transparent.
    pub fn to_image(&self, external: Option<&[u8]>) -> Result<Image> {
        let b = self.body()?;
        let pal = if self.has_palette() {
            words(&b.palette)
        } else {
            match external {
                Some(e) => words(e),
                None => crate::texel::gray(1 << gx_bits(self.format).unwrap_or(8).min(8)),
            }
        };
        let (w, h) = (self.width as usize, self.height as usize);
        decode_gx(self.format, w, h, w, &b.texels, &pal, true)
    }
}

/// The SDK LZ77 (0x10) stream as a streaming decoder reads it: output of `size` bytes,
/// stopping when the input runs out (rest zero) and reading zero for a copy before the
/// start. The whole input must be used.
fn streaming_lz77(s: &[u8], size: usize) -> Result<(Vec<u8>, bool, bool)> {
    if s.first() != Some(&0x10) || s.len() < 4 {
        return Err(Error::Decode("FTEX: not an LZ77 stream".into()));
    }
    let n = u32::from_le_bytes([s[1], s[2], s[3], 0]) as usize;
    if n != size {
        return Err(field("LZ77 size", n as u32));
    }
    let mut o: Vec<u8> = Vec::with_capacity(n);
    let mut p = 4;
    let (mut short, mut before) = (false, false);
    'outer: while o.len() < n {
        let Some(&f) = s.get(p) else {
            short = true;
            break;
        };
        p += 1;
        for bit in 0..8 {
            if o.len() >= n {
                break;
            }
            if f & (0x80 >> bit) != 0 {
                let (Some(&a), Some(&b)) = (s.get(p), s.get(p + 1)) else {
                    short = true;
                    p = s.len();
                    break 'outer;
                };
                p += 2;
                let len = (a >> 4) as usize + 3;
                let disp = ((a as usize & 15) << 8 | b as usize) + 1;
                for _ in 0..len {
                    let v = if disp > o.len() {
                        before = true;
                        0
                    } else {
                        o[o.len() - disp]
                    };
                    o.push(v);
                }
            } else {
                let Some(&v) = s.get(p) else {
                    short = true;
                    break 'outer;
                };
                p += 1;
                o.push(v);
            }
        }
    }
    o.truncate(n);
    o.resize(n, 0);
    if p != s.len() {
        return Err(Error::Trailing {
            what: "FTEX LZ77 stream",
            len: s.len() - p,
        });
    }
    Ok((o, short, before))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub name: Vec<u8>,
    pub stamp: [u8; 8],
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveTexture {
    pub width: u16,
    pub height: u16,
    pub palettes: Vec<Vec<u16>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    pub data_offset: u32,
    pub members: Vec<Member>,
}

impl Archive {
    /// The `BIT@` index of member 0.
    pub fn index(&self) -> Result<Vec<ArchiveTexture>> {
        let t = &self
            .members
            .first()
            .ok_or(field("member count", 0u32))?
            .data;
        let mut r = Rd::new(t, "BIT@ index");
        if &r.tag()? != b"BIT@" {
            return Err(field("index magic", 0u32));
        }
        let n = r.u32()?;
        if r.take(8)? != b"TEXTURES" {
            return Err(field("index tag", 0u32));
        }
        let mut v = Vec::new();
        for _ in 0..n {
            let width = r.u16()?;
            let height = r.u16()?;
            let np = r.u32()?;
            if r.take(8)? != b"PALETTES" {
                return Err(field("index palettes tag", 0u32));
            }
            let palettes = (0..np)
                .map(|_| r.take(32).map(words))
                .collect::<Result<_>>()?;
            v.push(ArchiveTexture {
                width,
                height,
                palettes,
            });
        }
        r.end()?;
        if v.len() + 1 != self.members.len() {
            return Err(field("index count", n));
        }
        for (t, m) in v.iter().zip(&self.members[1..]) {
            if m.data.len() != t.width as usize * t.height as usize / 2 {
                return Err(field("texel size", m.data.len() as u32));
            }
        }
        Ok(v)
    }

    /// Each texture with its first palette, index 0 transparent.
    pub fn images(&self) -> Result<Vec<Image>> {
        self.index()?
            .iter()
            .zip(&self.members[1..])
            .map(|(t, m)| {
                let (w, h) = (t.width as usize, t.height as usize);
                let pal = t.palettes.first().cloned().unwrap_or_default();
                decode_gx(3, w, h, w, &m.data, &pal, true)
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ftex {
    Texture(Texture),
    Archive(Archive),
}

fn pad64(n: usize) -> usize {
    n.div_ceil(64) * 64
}

impl Ftex {
    pub fn parse(d: &[u8]) -> Result<Self> {
        if d.get(..4) != Some(MAGIC) {
            return Err(Error::BadMagic);
        }
        let mut r = Rd::at(d, 4, "FTEX header");
        let a = r.u32()?;
        let b = r.u32()?;
        if a == 0x20 && 0x20 + b as usize == d.len() {
            Self::texture(d).map(Ftex::Texture)
        } else {
            Self::archive(d).map(Ftex::Archive)
        }
    }

    fn texture(d: &[u8]) -> Result<Texture> {
        let mut r = Rd::at(d, 12, "FTEX header");
        let body_size = r.u32()?;
        let tex_size = r.u32()?;
        let pal_size = r.u16()?;
        let flags = r.u8()?;
        let format = r.u8()?;
        let width = r.u16()?;
        let height = r.u16()?;
        let zero = r.u32()?;
        if zero != 0 {
            return Err(field("reserved", zero));
        }
        if flags & !7 != 0 || (flags & 1 != 0 && flags & 4 != 0) {
            return Err(field("flags", flags));
        }
        if (flags & 2 != 0) != (pal_size > 0) {
            return Err(field("palette flag/size", pal_size));
        }
        let bits = gx_bits(format).ok_or(field("GX format", format))?;
        if body_size != pal_size as u32 + tex_size {
            return Err(field("body_size", body_size));
        }
        if (tex_size as usize) < width as usize * height as usize * bits / 8 {
            return Err(field("tex_size", tex_size));
        }
        Ok(Texture {
            body_size,
            tex_size,
            pal_size,
            flags,
            format,
            width,
            height,
            stored: d[0x20..].to_vec(),
        })
    }

    fn archive(d: &[u8]) -> Result<Archive> {
        let mut r = Rd::at(d, 4, "FTEX archive");
        let data_size = r.u32()? as usize;
        let data_offset = r.u32()?;
        let n = r.u32()? as usize;
        if r.take(16)?.iter().any(|&b| b != 0) {
            return Err(field("archive header padding", 0u32));
        }
        let doff = data_offset as usize;
        let dir_end = 0x20 + 0x30 * n;
        if doff < dir_end || doff > d.len() || d[dir_end..doff].iter().any(|&b| b != 0) {
            return Err(field("data_offset", data_offset));
        }
        let mut members = Vec::with_capacity(n);
        let mut m = Rd::at(d, doff, "FTEX member");
        for _ in 0..n {
            let e = r.take(0x30)?;
            let nl = e[..0x20].iter().position(|&b| b == 0).unwrap_or(0x20);
            if e[nl..0x20].iter().any(|&b| b != 0) {
                return Err(field("member name padding", 0u32));
            }
            let zero = u32::from_le_bytes(e[0x20..0x24].try_into().unwrap());
            let size = u32::from_le_bytes(e[0x24..0x28].try_into().unwrap()) as usize;
            if zero != 0 {
                return Err(field("member entry", zero));
            }
            if m.take(4)? != b"FTX0" {
                return Err(field("member magic", 0u32));
            }
            let padded = m.u32()? as usize;
            let hs = m.u32()?;
            if hs != 0x40 || padded != pad64(size) || m.take(0x34)?.iter().any(|&b| b != 0) {
                return Err(field("member header", hs));
            }
            let body = m.take(padded)?;
            if body[size..].iter().any(|&b| b != 0) {
                return Err(field("member padding", 0u32));
            }
            members.push(Member {
                name: e[..nl].to_vec(),
                stamp: e[0x28..0x30].try_into().unwrap(),
                data: body[..size].to_vec(),
            });
        }
        if m.pos() - doff != data_size {
            return Err(field("data_size", data_size as u32));
        }
        let trailer = m.take(16)?;
        if trailer != b"FEOC\0\0\0\0\x10\0\0\0\0\0\0\0" {
            return Err(field("trailer", 0u32));
        }
        m.end()?;
        let a = Archive {
            data_offset,
            members,
        };
        a.index()?;
        Ok(a)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = MAGIC.to_vec();
        match self {
            Ftex::Texture(t) => {
                for v in [0x20, t.stored.len() as u32, t.body_size, t.tex_size] {
                    o.extend_from_slice(&v.to_le_bytes());
                }
                o.extend_from_slice(&t.pal_size.to_le_bytes());
                o.extend_from_slice(&[t.flags, t.format]);
                o.extend_from_slice(&t.width.to_le_bytes());
                o.extend_from_slice(&t.height.to_le_bytes());
                o.extend_from_slice(&[0; 4]);
                o.extend_from_slice(&t.stored);
            }
            Ftex::Archive(a) => {
                let mut body = Vec::new();
                for m in &a.members {
                    let p = pad64(m.data.len());
                    body.extend_from_slice(b"FTX0");
                    body.extend_from_slice(&(p as u32).to_le_bytes());
                    body.extend_from_slice(&0x40u32.to_le_bytes());
                    body.resize(body.len() + 0x34, 0);
                    body.extend_from_slice(&m.data);
                    body.resize(body.len() + p - m.data.len(), 0);
                }
                for v in [body.len() as u32, a.data_offset, a.members.len() as u32] {
                    o.extend_from_slice(&v.to_le_bytes());
                }
                o.resize(0x20, 0);
                for m in &a.members {
                    let mut name = m.name.clone();
                    name.resize(0x20, 0);
                    o.extend_from_slice(&name);
                    o.extend_from_slice(&[0; 4]);
                    o.extend_from_slice(&(m.data.len() as u32).to_le_bytes());
                    o.extend_from_slice(&m.stamp);
                }
                o.resize(a.data_offset as usize, 0);
                o.extend_from_slice(&body);
                o.extend_from_slice(b"FEOC\0\0\0\0\x10\0\0\0\0\0\0\0");
            }
        }
        o
    }
}
