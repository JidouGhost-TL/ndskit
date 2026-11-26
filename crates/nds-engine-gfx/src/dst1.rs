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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dst1 {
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
        d.len() >= HEADER && d.starts_with(MAGIC) && d[4..8] == VERSION
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return Err(Error::BadMagic);
        }
        let u16at = |o: usize| u16::from_le_bytes([d[o], d[o + 1]]);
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
        let need = texel_bytes(self.format, self.width as usize, self.height as usize);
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
        decode_gx(fmt, w, h, w, &self.texels, &words(&self.palette), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(format: u16) -> Dst1 {
        Dst1 {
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
