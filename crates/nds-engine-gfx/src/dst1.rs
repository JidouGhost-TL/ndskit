//! `DST1` (`.dst`, often inside a zlib `.dst.zl`): one engine's paletted GX textures.
//!
//! Typed from the engine's texture loader in our decompiles. It reads the file
//! sequentially: the first 4 bytes are compared with `"DST1"` and the next 4 with
//! `02 01 01 01`; then `u16` texel format, `u16` (stored, not checked), `u16` width,
//! `u16` height and `u16` palette color count. It reads `colors * 2` bytes of BGR555
//! palette and then the texels: `w * h / 4` bytes for format 2, `w * h / 2` for
//! format 3 and `w * h` for every other format. Both buffers are uploaded to texture
//! and palette memory as they are, so the texels are GX texels in linear rows
//! (format codes as in the GX texture image parameter: 1 A3I5, 2 four-color, 3
//! sixteen-color, 4 256-color, 6 A5I3).
//!
//! ```text
//! 0x00 'DST1'  02 01 01 01  u16 format  u16 flags  u16 width  u16 height
//! 0x10 u16 colors  palette[colors] (BGR555)  texels
//! ```
//!
//! The loader stops after the texels; every corpus file ends there, and anything after
//! would be kept as [`Dst1::tail`].
//!
//! Two other engines' loaders in our decompiles read files with the same magic
//! ([`Layout`]):
//!
//! - [`Layout::Short`]: the same magic and `02 01 01 01` check, then four `u16`
//!   (format, width, height, color count, no flags word), `colors * 2` palette bytes and
//!   `w * h / 2` texel bytes for format 3, `w * h` for every other format. The header
//!   is not self-describing, so a file is read this way only when the flags layout does
//!   not end exactly at the end of the data and this one does.
//! - [`Layout::Page`]: the first word is not checked against the magic beyond its last
//!   byte (`'0'` adds a palette the `'1'` files do not have); then `u32` width shift,
//!   `u32` height shift (side `8 << shift`) and `u32` GX format, then the texels:
//!   `w * h / 4 * k` bytes with `k` = 4, 1, 2, 4, 4, 8 for formats 1, 2, 3, 4, 6, 7. The
//!   palette lives outside the file; [`Dst1::to_image`] draws the indices as a gray ramp.
//!
//! ```text
//! Short: 0x00 'DST1'  02 01 01 01  u16 format  u16 width  u16 height  u16 colors
//!        0x10 palette[colors]  texels
//! Page:  0x00 'DST1'  u32 wshift  u32 hshift  u32 format   0x10 texels
//! ```

#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;

use crate::error::{field, Error, Result};
use crate::texel::{decode_gx, words};

pub const MAGIC: &[u8; 4] = b"DST1";
pub const VERSION: [u8; 4] = [2, 1, 1, 1];
const HEADER: usize = 0x12;
/// The largest canvas side the reader accepts (GX textures go up to 1024).
const MAX_SIDE: u16 = 1024;

/// Which loader's header layout a file has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    /// `u16` format, flags, width, height, colors (0x12-byte header).
    #[default]
    Flags,
    /// `u16` format, width, height, colors (0x10-byte header, no flags word).
    Short,
    /// `u32` width shift, height shift, format; no version word and no palette.
    Page,
}

const SHORT_HEADER: usize = 0x10;
const PAGE_HEADER: usize = 0x10;

/// Texel bytes per four texels in the page layout, by GX format (0 = not loadable).
fn page_quad_bytes(format: u16) -> usize {
    match format {
        2 => 1,
        3 => 2,
        1 | 4 | 6 => 4,
        7 => 8,
        _ => 0,
    }
}

/// Texel bytes the short-layout loader reads.
fn short_texel_bytes(format: u16, w: usize, h: usize) -> usize {
    if format == 3 {
        w * h / 2
    } else {
        w * h
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dst1 {
    /// The header layout.
    pub layout: Layout,
    /// GX texel format code (`u16 @ +0x08`).
    pub format: u16,
    /// `u16 @ +0x0A`, stored and not checked by the loader.
    pub flags: u16,
    pub width: u16,
    pub height: u16,
    /// BGR555 palette, `colors * 2` bytes.
    pub palette: Vec<u8>,
    pub texels: Vec<u8>,
    /// Bytes after the texels (none in the corpus).
    pub tail: Vec<u8>,
}

/// Texel bytes the loader reads for `format`, `w`, `h`.
pub fn texel_bytes(format: u16, w: usize, h: usize) -> usize {
    match format {
        2 => w * h / 4,
        3 => w * h / 2,
        _ => w * h,
    }
}

impl Dst1 {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= HEADER && d.starts_with(MAGIC) && (d[4..8] == VERSION || Self::page_fits(d))
    }

    /// The page layout: shifts and format in range and the texels end the data exactly.
    fn page_fits(d: &[u8]) -> bool {
        if d.len() < PAGE_HEADER || !d.starts_with(MAGIC) {
            return false;
        }
        let u32at = |o: usize| u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]);
        let (ws, hs, f) = (u32at(4), u32at(8), u32at(0xC));
        if ws > 7 || hs > 7 || f > 7 || page_quad_bytes(f as u16) == 0 {
            return false;
        }
        let (w, h) = (8usize << ws, 8usize << hs);
        d.len() == PAGE_HEADER + w * h / 4 * page_quad_bytes(f as u16)
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if d.len() < HEADER || !d.starts_with(MAGIC) {
            return Err(Error::BadMagic);
        }
        if !Self::probe(d) {
            // Neither loader accepts it: the flags/short loaders compare this word with
            // `02 01 01 01`, and it is no page header that ends at the end of the data.
            return Err(field(
                "DST1 version word",
                u32::from_le_bytes([d[4], d[5], d[6], d[7]]),
            ));
        }
        if d[4..8] != VERSION {
            let u32at = |o: usize| u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]);
            return Ok(Self {
                layout: Layout::Page,
                format: u32at(0xC) as u16,
                flags: 0,
                width: 8 << u32at(4),
                height: 8 << u32at(8),
                palette: Vec::new(),
                texels: d[PAGE_HEADER..].to_vec(),
                tail: Vec::new(),
            });
        }
        let u16at = |o: usize| u16::from_le_bytes([d[o], d[o + 1]]);
        let (format, width, height, colors) = (u16at(8), u16at(0xA), u16at(0xC), u16at(0xE));
        let flags_end = HEADER
            + 2 * u16at(0x10) as usize
            + texel_bytes(format, u16at(0xC) as usize, u16at(0xE) as usize);
        let short_end = SHORT_HEADER
            + 2 * colors as usize
            + short_texel_bytes(format, width as usize, height as usize);
        if flags_end != d.len()
            && short_end == d.len()
            && (1..=MAX_SIDE).contains(&width)
            && (1..=MAX_SIDE).contains(&height)
        {
            let pal_end = SHORT_HEADER + 2 * colors as usize;
            return Ok(Self {
                layout: Layout::Short,
                format,
                flags: 0,
                width,
                height,
                palette: d[SHORT_HEADER..pal_end].to_vec(),
                texels: d[pal_end..].to_vec(),
                tail: Vec::new(),
            });
        }
        let (format, flags, width, height, colors) =
            (u16at(8), u16at(0xA), u16at(0xC), u16at(0xE), u16at(0x10));
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            return Err(field(
                "DST1 canvas size",
                u32::from(width) << 16 | u32::from(height),
            ));
        }
        let pal_end = HEADER + 2 * colors as usize;
        let tex_end = pal_end + texel_bytes(format, width as usize, height as usize);
        if tex_end > d.len() {
            return Err(Error::Truncated {
                what: "DST1 palette and texels",
                need: tex_end,
                have: d.len(),
            });
        }
        Ok(Self {
            layout: Layout::Flags,
            format,
            flags,
            width,
            height,
            palette: d[HEADER..pal_end].to_vec(),
            texels: d[pal_end..tex_end].to_vec(),
            tail: d[tex_end..].to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let (w, h) = (self.width as usize, self.height as usize);
        match self.layout {
            Layout::Flags => {}
            Layout::Short => {
                if self.texels.len() != short_texel_bytes(self.format, w, h)
                    || !self.palette.len().is_multiple_of(2)
                    || self.palette.len() > 0x1FFFE
                    || self.flags != 0
                {
                    return Err(Error::Decode(
                        "DST1: texel or palette size does not match the header".into(),
                    ));
                }
                let mut out =
                    Vec::with_capacity(SHORT_HEADER + self.palette.len() + self.texels.len());
                out.extend_from_slice(MAGIC);
                out.extend_from_slice(&VERSION);
                for v in [
                    self.format,
                    self.width,
                    self.height,
                    (self.palette.len() / 2) as u16,
                ] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
                out.extend_from_slice(&self.palette);
                out.extend_from_slice(&self.texels);
                out.extend_from_slice(&self.tail);
                return Ok(out);
            }
            Layout::Page => {
                let shift = |v: usize| (3..=10).find(|&k| 1usize << k == v).map(|k| k as u32 - 3);
                let q = page_quad_bytes(self.format);
                let (Some(ws), Some(hs)) = (shift(w), shift(h)) else {
                    return Err(Error::Decode("DST1: page sides must be 8 << 0..=7".into()));
                };
                if q == 0 || self.texels.len() != w * h / 4 * q || !self.palette.is_empty() {
                    return Err(Error::Decode(
                        "DST1: page texels do not match the header".into(),
                    ));
                }
                let mut out = Vec::with_capacity(PAGE_HEADER + self.texels.len() + self.tail.len());
                out.extend_from_slice(MAGIC);
                for v in [ws, hs, u32::from(self.format)] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
                out.extend_from_slice(&self.texels);
                out.extend_from_slice(&self.tail);
                return Ok(out);
            }
        }
        let need = texel_bytes(self.format, w, h);
        if self.texels.len() != need
            || !self.palette.len().is_multiple_of(2)
            || self.palette.len() > 0x1FFFE
        {
            return Err(Error::Decode(
                "DST1: texel or palette size does not match the header".into(),
            ));
        }
        let mut out = Vec::with_capacity(HEADER + self.palette.len() + need + self.tail.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION);
        for v in [
            self.format,
            self.flags,
            self.width,
            self.height,
            (self.palette.len() / 2) as u16,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&self.palette);
        out.extend_from_slice(&self.texels);
        out.extend_from_slice(&self.tail);
        Ok(out)
    }

    pub fn colors(&self) -> usize {
        self.palette.len() / 2
    }

    /// The texture as RGBA (formats 1, 2, 3, 4 and 6; the loader treats any other code
    /// as one byte per texel, drawn here as 256-color).
    pub fn to_image(&self) -> Result<Image> {
        let fmt = match self.format {
            f @ (1 | 2 | 3 | 4 | 6) => f as u8,
            _ => 4,
        };
        let (w, h) = (self.width as usize, self.height as usize);
        if self.layout == Layout::Page {
            let fmt = self.format as u8;
            let n: u16 = match fmt {
                1 => 32,
                2 => 4,
                3 => 16,
                6 => 8,
                _ => 256,
            };
            let gray: Vec<u16> = (0..n)
                .map(|i| {
                    let g = i * 31 / (n - 1).max(1);
                    g | g << 5 | g << 10
                })
                .collect();
            return decode_gx(fmt, w, h, w, &self.texels, &gray, false);
        }
        decode_gx(fmt, w, h, w, &self.texels, &words(&self.palette), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(format: u16) -> Dst1 {
        Dst1 {
            layout: Layout::Flags,
            format,
            flags: 1,
            width: 16,
            height: 8,
            palette: (0..32u16).flat_map(|c| (c * 0x421).to_le_bytes()).collect(),
            texels: (0..texel_bytes(format, 16, 8)).map(|i| i as u8).collect(),
            tail: Vec::new(),
        }
    }

    #[test]
    fn round_trips_every_texel_size() {
        for f in [1, 2, 3, 4, 6] {
            let d = sample(f).to_bytes().unwrap();
            let s = Dst1::parse(&d).unwrap();
            assert_eq!(s, sample(f));
            assert_eq!(s.to_bytes().unwrap(), d);
            let img = s.to_image().unwrap();
            assert_eq!((img.width, img.height), (16, 8));
        }
        assert_eq!(sample(2).to_bytes().unwrap().len(), HEADER + 64 + 32);
    }

    #[test]
    fn round_trips_short_and_page_layouts() {
        let mut s = sample(3);
        s.layout = Layout::Short;
        s.flags = 0;
        s.texels.truncate(short_texel_bytes(3, 16, 8));
        let d = s.to_bytes().unwrap();
        assert_eq!(d.len(), SHORT_HEADER + 64 + 64);
        let p = Dst1::parse(&d).unwrap();
        assert_eq!(p, s);
        let p = Dst1 {
            layout: Layout::Page,
            format: 1,
            flags: 0,
            width: 32,
            height: 16,
            palette: Vec::new(),
            texels: (0..512).map(|i| i as u8).collect(),
            tail: Vec::new(),
        };
        let d = p.to_bytes().unwrap();
        assert_eq!(&d[4..16], &[2, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(Dst1::parse(&d).unwrap(), p);
        assert_eq!(p.to_image().unwrap().width, 32);
        assert!(Dst1::parse(&d[..d.len() - 1]).is_err());
    }

    #[test]
    fn rejects_malformed() {
        let d = sample(3).to_bytes().unwrap();
        assert!(Dst1::parse(&d[..d.len() - 1]).is_err());
        let mut v = d.clone();
        v[4] = 3;
        assert!(Dst1::parse(&v).is_err());
        let mut z = d.clone();
        z[0xC] = 0;
        assert!(Dst1::parse(&z).is_err());
        assert!(Dst1::parse(b"DST1").is_err());
    }
}
