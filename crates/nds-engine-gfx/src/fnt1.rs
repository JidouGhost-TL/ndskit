//! `FNT1` (`.fnt`): one engine's bitmap fonts, a single strip of glyph cells.
//!
//! Typed from the engine's font loader in our decompiles. It appends `.fnt` to the font
//! name, loads the file and (the magic is never compared) reads:
//!
//! - pixels at `file + u32 @ +0x04`, `u32 @ +0x0C` bytes, one byte per pixel;
//! - the strip width `u32 @ +0x08` (kept as a u16);
//! - glyph records at `file + u32 @ +0x10`, `u32 @ +0x14` bytes, `u32 @ +0x18` of them,
//!   12 bytes each (the loader copies them field by field: u32 code, u16 x, then six
//!   bytes);
//! - the palette at `file + u32 @ +0x1C`, `u32 @ +0x20` bytes of BGR555 colors; a pixel
//!   value below `palette_size / 2` is a palette index (the loader's recoloring pass
//!   leaves 0 and 1 alone and remaps the others through the palette's luminance).
//!
//! Checked on every corpus file: the sections follow each other in that order and end
//! the file, the pixel block is the strip (`width × glyph height`) padded to 4 bytes,
//! every glyph has the same height, and the last record is the code `0x0D`.
//!
//! ```text
//! 0x00 'FNT1'  u32 pixels_offset(0x40)  u32 width  u32 pixels_size
//! 0x10 u32 glyphs_offset  u32 glyphs_size  u32 glyph_count  u32 palette_offset
//! 0x20 u32 palette_size  0x24..0x40 (not read)
//! pixels | glyphs (12 bytes each) | palette
//! ```

#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;

use crate::error::{field, Error, Result};
use crate::texel::{bgr555, put};

pub const MAGIC: &[u8; 4] = b"FNT1";
const HEADER: usize = 0x40;
const GLYPH: usize = 12;

/// One 12-byte glyph record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glyph {
    /// The character: ASCII, or a UTF-8 sequence read as a little-endian number.
    pub code: u32,
    /// Left column of the cell in the strip.
    pub x: u16,
    /// Bytes 6..12 as stored: 0, advance, height, ink width, y bearing (signed), 0.
    pub bytes: [u8; 6],
}

impl Glyph {
    pub fn advance(&self) -> u8 {
        self.bytes[1]
    }
    pub fn height(&self) -> u8 {
        self.bytes[2]
    }
    pub fn ink_width(&self) -> u8 {
        self.bytes[3]
    }
    pub fn bearing_y(&self) -> i8 {
        self.bytes[4] as i8
    }
    /// The character as text when `code` is ASCII or a UTF-8 sequence.
    pub fn text(&self) -> Option<String> {
        let b = self.code.to_be_bytes();
        let start = b.iter().position(|&x| x != 0)?;
        core::str::from_utf8(&b[start..]).ok().map(str::to_string)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fnt1 {
    pub width: u32,
    /// `0x24..0x40` as stored.
    pub reserved: Vec<u8>,
    /// The pixel block (strip plus its padding to 4).
    pub pixels: Vec<u8>,
    pub glyphs: Vec<Glyph>,
    /// BGR555 colors.
    pub palette: Vec<u8>,
}

fn rd(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

impl Fnt1 {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= HEADER && d.starts_with(MAGIC)
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return Err(Error::BadMagic);
        }
        let f: Vec<usize> = (1..9).map(|k| rd(d, 4 * k) as usize).collect();
        let (po, width, ps, go, gs, gc, co, cs) = (f[0], f[1], f[2], f[3], f[4], f[5], f[6], f[7]);
        if po != HEADER {
            return Err(field("pixels offset", po as u64));
        }
        if go != po + ps || gs != gc * GLYPH || co != go + gs || co.checked_add(cs) != Some(d.len())
        {
            return Err(Error::Decode(
                "FNT1: sections do not chain to the end of the file".into(),
            ));
        }
        if gc == 0 || width == 0 || width > 0xFFFF || cs % 2 != 0 || cs == 0 {
            return Err(field(
                "glyph count, width or palette size",
                (gc | width | cs) as u64,
            ));
        }
        let glyphs: Vec<Glyph> = d[go..go + gs]
            .chunks_exact(GLYPH)
            .map(|g| Glyph {
                code: u32::from_le_bytes(g[0..4].try_into().unwrap()),
                x: u16::from_le_bytes([g[4], g[5]]),
                bytes: g[6..12].try_into().unwrap(),
            })
            .collect();
        let h = glyphs[0].height() as usize;
        if glyphs.iter().any(|g| g.height() as usize != h) {
            return Err(Error::Decode("FNT1: glyph heights differ".into()));
        }
        if ps != (width * h).div_ceil(4) * 4 {
            return Err(field("pixels size", ps as u64));
        }
        if glyphs.last().map(|g| g.code) != Some(0x0D) {
            return Err(Error::Decode(
                "FNT1: last glyph is not the 0x0D terminator".into(),
            ));
        }
        Ok(Self {
            width: width as u32,
            reserved: d[0x24..HEADER].to_vec(),
            pixels: d[po..po + ps].to_vec(),
            glyphs,
            palette: d[co..].to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let po = HEADER;
        let go = po + self.pixels.len();
        let gs = self.glyphs.len() * GLYPH;
        let co = go + gs;
        let mut o = Vec::with_capacity(co + self.palette.len());
        o.extend_from_slice(MAGIC);
        for v in [
            po,
            self.width as usize,
            self.pixels.len(),
            go,
            gs,
            self.glyphs.len(),
            co,
            self.palette.len(),
        ] {
            o.extend_from_slice(&(v as u32).to_le_bytes());
        }
        o.extend_from_slice(&self.reserved);
        o.extend_from_slice(&self.pixels);
        for g in &self.glyphs {
            o.extend_from_slice(&g.code.to_le_bytes());
            o.extend_from_slice(&g.x.to_le_bytes());
            o.extend_from_slice(&g.bytes);
        }
        o.extend_from_slice(&self.palette);
        o
    }

    pub fn height(&self) -> usize {
        self.glyphs[0].height() as usize
    }

    pub fn colors(&self) -> usize {
        self.palette.len() / 2
    }

    /// The strip as RGBA: each pixel through the palette, index 0 transparent.
    pub fn to_image(&self) -> Image {
        let (w, h) = (self.width as usize, self.height());
        let mut img = crate::texel::canvas(w, h);
        for y in 0..h {
            for x in 0..w {
                let p = self.pixels[y * w + x] as usize;
                let px = if p == 0 || 2 * p + 2 > self.palette.len() {
                    [0; 4]
                } else {
                    bgr555(
                        u16::from_le_bytes([self.palette[2 * p], self.palette[2 * p + 1]]),
                        255,
                    )
                };
                put(&mut img, x, y, px);
            }
        }
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Fnt1 {
        let g = |code, x| Glyph {
            code,
            x,
            bytes: [0, 5, 3, 4, 0xFE, 0],
        };
        Fnt1 {
            width: 6,
            reserved: vec![0; 0x1C],
            pixels: {
                let mut p = vec![0, 1, 1, 0, 1, 0, 1, 1, 0, 0, 1, 0, 0, 1, 1, 1, 1, 0];
                p.extend([0, 0]);
                p
            },
            glyphs: vec![g(0x3F, 0), g(0xC3BC, 3), g(0x0D, 0)],
            palette: vec![0x08, 0x91, 0x00, 0x80],
        }
    }

    #[test]
    fn round_trips() {
        let d = sample().to_bytes();
        let f = Fnt1::parse(&d).unwrap();
        assert_eq!(f, sample());
        assert_eq!(f.to_bytes(), d);
        assert_eq!(f.glyphs[1].text().as_deref(), Some("ü"));
        let img = f.to_image();
        assert_eq!((img.width, img.height), (6, 3));
    }

    #[test]
    fn rejects_malformed() {
        let d = sample().to_bytes();
        assert!(Fnt1::parse(&d[..d.len() - 2]).is_err());
        let mut bad = d.clone();
        bad[8] = 7;
        assert!(Fnt1::parse(&bad).is_err());
        assert!(Fnt1::parse(b"FNT1").is_err());
    }
}
