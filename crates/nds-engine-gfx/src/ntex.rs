//! `NTEX` (`.tex`, `.ntx`, `.ntxc`, `.lzb`, `.pal`): three unrelated texture layouts that
//! share the signature.
//!
//! **`Header32`**, typed from the retail loader of one engine family: the loader reads
//! the whole file, copies the 0x20-byte header field by field, allocates texture and
//! palette VRAM from `texel_bytes` and `palette_bytes`, uploads the palette from 0x20
//! and the texels from `0x20 + palette_bytes`, and builds `TEXIMAGE_PARAM` from
//! `gx_format` (bits 26–28) and the width/height (rounded up to a size code). A palette
//! is chosen as `palette_base + index * colors`; `pltt_format` picks the palette base
//! unit. Fields 0x14–0x1F are copied but not interpreted by any decompiled reader; the
//! `kind`/`extra` meanings below are derived from the files (they decode correctly that
//! way and not otherwise).
//!
//! ```text
//! 0x00 'NTEX'  0x04 u32 texel_bytes  0x08 u16 palette_bytes (= colors * palettes * 2)
//! 0x0A u16 width  0x0C u16 height  0x0E u16 colors  0x10 u16 palettes
//! 0x12 u8 gx_format (0 = palette-only)  0x13 u8 pltt_format (7)  0x14 u16 flag
//! 0x16 u16 width2  0x18 u16 height2  0x1A u16 kind (0/1 linear rows, 2 = 8x8
//! characters, 3 = characters after `extra` leading bytes; a last partial row of
//! characters keeps only its lines)  0x1C u32 extra
//! 0x20 palette, texels; a palette-only file may keep stale bytes after the declared end
//! ```
//!
//! **`Pow2`** and **`Compact`** come from titles with no decompiled reader; their layouts
//! are derived from the files alone (every file of those titles fits exactly):
//!
//! ```text
//! Pow2:    'NTEX' u32 gx_format, flag, s_log, t_log, width, height, colors, texel_bytes,
//!          field24; zero to 0x200; colors BGR555 zero-padded to 0x400; texels, rows of
//!          8 << s_log texels
//! Compact: 'NTEX' u32 gx_format, s_log, t_log; (8<<s)x(8<<t) texels; BGR555 palette to the end
//! ```
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;

use crate::error::{field, Error, Result};
use crate::rd::Rd;
use crate::texel::{decode_gx, gx_bits, untile, words};

pub const MAGIC: &[u8; 4] = b"NTEX";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header32 {
    pub width: u16,
    pub height: u16,
    pub colors: u16,
    pub palettes: u16,
    pub gx_format: u8,
    pub pltt_format: u8,
    pub flag: u16,
    pub width2: u16,
    pub height2: u16,
    pub kind: u16,
    pub extra: u32,
    pub palette: Vec<u8>,
    pub texels: Vec<u8>,
    /// Bytes after the declared end (palette-only files).
    pub trailing: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pow2 {
    pub gx_format: u32,
    pub flag: u32,
    pub s_log: u32,
    pub t_log: u32,
    pub width: u32,
    pub height: u32,
    pub field24: u32,
    pub palette: Vec<u8>,
    pub texels: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compact {
    pub gx_format: u32,
    pub s_log: u32,
    pub t_log: u32,
    pub texels: Vec<u8>,
    pub palette: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ntex {
    Header32(Header32),
    Pow2(Pow2),
    Compact(Compact),
}

fn texel_bytes(fmt: u32, w: u64, h: u64) -> Option<u64> {
    Some(w * h * gx_bits(u8::try_from(fmt).ok()?)? as u64 / 8)
}

impl Ntex {
    pub fn parse(d: &[u8]) -> Result<Self> {
        if d.get(..4) != Some(MAGIC) {
            return Err(Error::BadMagic);
        }
        if let Some(h) = Self::header32(d)? {
            return Ok(Ntex::Header32(h));
        }
        if let Some(p) = Self::pow2(d)? {
            return Ok(Ntex::Pow2(p));
        }
        Self::compact(d).map(Ntex::Compact)
    }

    /// `Ok(None)` when the header does not describe this layout.
    fn header32(d: &[u8]) -> Result<Option<Header32>> {
        if d.len() < 0x20 {
            return Ok(None);
        }
        let mut r = Rd::at(d, 4, "NTEX header");
        let tb = r.u32()? as usize;
        let pb = r.u16()? as usize;
        let width = r.u16()?;
        let height = r.u16()?;
        let colors = r.u16()?;
        let palettes = r.u16()?;
        let gx_format = r.u8()?;
        let pltt_format = r.u8()?;
        let flag = r.u16()?;
        let width2 = r.u16()?;
        let height2 = r.u16()?;
        let kind = r.u16()?;
        let extra = r.u32()?;
        let end = 0x20 + pb + tb;
        let fits = d.len() == end || (tb == 0 && d.len() > end);
        if !fits || pb != colors as usize * palettes as usize * 2 || pltt_format != 7 {
            return Ok(None);
        }
        if gx_format == 0 {
            if tb != 0 || width != 0 || height != 0 {
                return Err(field("palette-only file with texels", tb as u32));
            }
        } else {
            let base = texel_bytes(gx_format as u32, width as u64, height as u64)
                .filter(|_| gx_format != 5)
                .ok_or(field("gx_format", gx_format))?;
            if tb as u64 != base + extra as u64 {
                return Err(field("texel_bytes", tb as u32));
            }
            if (extra == 0) != (kind != 3) || kind > 3 {
                return Err(field("kind/extra", kind));
            }
            if kind >= 2 && width % 8 != 0 {
                return Err(field("character texture size", width));
            }
        }
        Ok(Some(Header32 {
            width,
            height,
            colors,
            palettes,
            gx_format,
            pltt_format,
            flag,
            width2,
            height2,
            kind,
            extra,
            palette: d[0x20..0x20 + pb].to_vec(),
            texels: d[0x20 + pb..end].to_vec(),
            trailing: d[end..].to_vec(),
        }))
    }

    fn pow2(d: &[u8]) -> Result<Option<Pow2>> {
        if d.len() < 0x400 {
            return Ok(None);
        }
        let mut r = Rd::at(d, 4, "NTEX header");
        let v: Vec<u32> = (0..9).map(|_| r.u32()).collect::<Result<_>>()?;
        let (fmt, flag, s, t, w, h, nc, tb, f24) =
            (v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], v[8]);
        let bits = u8::try_from(fmt).ok().and_then(gx_bits);
        if bits.is_none() || s > 7 || t > 7 || d.len() != 0x400 + tb as usize {
            return Ok(None);
        }
        if d[0x28..0x200].iter().any(|&b| b != 0) {
            return Err(field("header padding", 0u32));
        }
        if nc > 256 || d[0x200 + 2 * nc as usize..0x400].iter().any(|&b| b != 0) {
            return Err(field("palette padding", nc));
        }
        if w > 8 << s || h > 8 << t || flag > 1 {
            return Err(field("size", w));
        }
        let stride = 8u64 << s;
        let rows_h = texel_bytes(fmt, stride, h as u64).unwrap();
        let rows_t = texel_bytes(fmt, stride, 8 << t).unwrap();
        if tb as u64 != rows_h && tb as u64 != rows_t {
            return Err(field("texel_bytes", tb));
        }
        Ok(Some(Pow2 {
            gx_format: fmt,
            flag,
            s_log: s,
            t_log: t,
            width: w,
            height: h,
            field24: f24,
            palette: d[0x200..0x200 + 2 * nc as usize].to_vec(),
            texels: d[0x400..].to_vec(),
        }))
    }

    fn compact(d: &[u8]) -> Result<Compact> {
        let mut r = Rd::at(d, 4, "NTEX header");
        let fmt = r.u32()?;
        let s = r.u32()?;
        let t = r.u32()?;
        if s > 7 || t > 7 {
            return Err(field("size code", s.max(t)));
        }
        let tb = texel_bytes(fmt, 8 << s, 8 << t).ok_or(field("gx_format", fmt))? as usize;
        let texels = r.take(tb)?.to_vec();
        let palette = r.rest().to_vec();
        if !palette.len().is_multiple_of(2) || palette.len() > 512 {
            return Err(field("palette size", palette.len() as u32));
        }
        Ok(Compact {
            gx_format: fmt,
            s_log: s,
            t_log: t,
            texels,
            palette,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = MAGIC.to_vec();
        match self {
            Ntex::Header32(h) => {
                o.extend_from_slice(&(h.texels.len() as u32).to_le_bytes());
                o.extend_from_slice(&(h.palette.len() as u16).to_le_bytes());
                for v in [h.width, h.height, h.colors, h.palettes] {
                    o.extend_from_slice(&v.to_le_bytes());
                }
                o.extend_from_slice(&[h.gx_format, h.pltt_format]);
                for v in [h.flag, h.width2, h.height2, h.kind] {
                    o.extend_from_slice(&v.to_le_bytes());
                }
                o.extend_from_slice(&h.extra.to_le_bytes());
                o.extend_from_slice(&h.palette);
                o.extend_from_slice(&h.texels);
                o.extend_from_slice(&h.trailing);
            }
            Ntex::Pow2(p) => {
                for v in [
                    p.gx_format,
                    p.flag,
                    p.s_log,
                    p.t_log,
                    p.width,
                    p.height,
                    (p.palette.len() / 2) as u32,
                    p.texels.len() as u32,
                    p.field24,
                ] {
                    o.extend_from_slice(&v.to_le_bytes());
                }
                o.resize(0x200, 0);
                o.extend_from_slice(&p.palette);
                o.resize(0x400, 0);
                o.extend_from_slice(&p.texels);
            }
            Ntex::Compact(c) => {
                for v in [c.gx_format, c.s_log, c.t_log] {
                    o.extend_from_slice(&v.to_le_bytes());
                }
                o.extend_from_slice(&c.texels);
                o.extend_from_slice(&c.palette);
            }
        }
        o
    }

    pub fn layout_name(&self) -> &'static str {
        match self {
            Ntex::Header32(_) => "header32",
            Ntex::Pow2(_) => "pow2",
            Ntex::Compact(_) => "compact",
        }
    }

    pub fn gx_format(&self) -> u8 {
        match self {
            Ntex::Header32(h) => h.gx_format,
            Ntex::Pow2(p) => p.gx_format as u8,
            Ntex::Compact(c) => c.gx_format as u8,
        }
    }

    /// Palette colors.
    pub fn colors(&self) -> Vec<u16> {
        words(match self {
            Ntex::Header32(h) => &h.palette,
            Ntex::Pow2(p) => &p.palette,
            Ntex::Compact(c) => &c.palette,
        })
    }

    /// The texture with its first palette, color 0 opaque (the files carry no
    /// transparency flag; the game passes it at run time). `None` for a palette-only
    /// file.
    pub fn to_image(&self) -> Result<Option<Image>> {
        let pal = self.colors();
        let img = match self {
            Ntex::Header32(h) => {
                if h.gx_format == 0 {
                    return Ok(None);
                }
                let (w, ht) = (h.width as usize, h.height as usize);
                let bits = gx_bits(h.gx_format).unwrap();
                let lin;
                let tex = if h.kind >= 2 {
                    lin = untile(&h.texels[h.extra as usize..], w, ht, bits)?;
                    &lin
                } else {
                    &h.texels
                };
                decode_gx(h.gx_format, w, ht, w, tex, &pal, false)?
            }
            Ntex::Pow2(p) => decode_gx(
                p.gx_format as u8,
                p.width as usize,
                p.height as usize,
                8 << p.s_log,
                &p.texels,
                &pal,
                false,
            )?,
            Ntex::Compact(c) => {
                let (w, h) = (8usize << c.s_log, 8usize << c.t_log);
                decode_gx(c.gx_format as u8, w, h, w, &c.texels, &pal, false)?
            }
        };
        Ok(Some(img))
    }
}
