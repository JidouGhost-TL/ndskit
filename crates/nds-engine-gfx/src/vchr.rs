//! `VCHR` character files and their partners `VPAL` (palette) and `VSCR` (screen).
//!
//! Typed from the retail loaders of one engine: the character loader reads the file,
//! copies the 0x8C-byte header, checks the signature and `version == 0x100`, and takes
//! the characters from 0x8C; the upload size is `(mode ? 0x40 : 0x20) * width * height`.
//! A screen names its characters and the characters name their palette by a path from
//! the filesystem root (empty = none); a missing file is retried as `<path>.lz`
//! (LZ77-compressed). The palette loader reads `colors * palettes` BGR555 after a
//! 10-byte header; the screen loader reads `width * height` text-BG entries.
//!
//! ```text
//! VCHR: 'VCHR' u16 0x100 char palette_path[0x80] u16 width u16 height u16 mode
//!       (0 = 4bpp, else 8bpp); width*height 8x8 characters
//! VPAL: 'VPAL' u16 0x100 u16 colors_per_palette u16 palettes; BGR555 colors
//! VSCR: 'VSCR' u16 0x100 char characters_path[0x80] u16 width u16 height u16 reserved;
//!       width*height u16 text-BG entries
//! ```
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;

use crate::error::{field, Error, Result};
use crate::rd::Rd;
use crate::texel::{bgr555, canvas, char_pixel, gray, put, words};

const VERSION: u16 = 0x100;

fn path(b: &[u8]) -> Result<Vec<u8>> {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    if b[n..].iter().any(|&c| c != 0) {
        return Err(field("path padding", 0u32));
    }
    Ok(b[..n].to_vec())
}

fn put_path(o: &mut Vec<u8>, p: &[u8]) {
    let mut b = p.to_vec();
    b.resize(0x80, 0);
    o.extend_from_slice(&b);
}

fn header(d: &[u8], magic: &[u8; 4]) -> Result<()> {
    if d.get(..4) != Some(magic) {
        return Err(Error::BadMagic);
    }
    match d.get(4..6) {
        Some(v) if u16::from_le_bytes([v[0], v[1]]) == VERSION => Ok(()),
        Some(v) => Err(field("version", u16::from_le_bytes([v[0], v[1]]))),
        None => Err(Error::Truncated {
            what: "header",
            need: 6,
            have: d.len(),
        }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vchr {
    /// Palette path (from the filesystem root), empty for none.
    pub palette_path: Vec<u8>,
    pub width: u16,
    pub height: u16,
    pub mode: u16,
    pub chars: Vec<u8>,
}

impl Vchr {
    pub fn parse(d: &[u8]) -> Result<Self> {
        header(d, b"VCHR")?;
        let mut r = Rd::at(d, 6, "VCHR");
        let palette_path = path(r.take(0x80)?)?;
        let width = r.u16()?;
        let height = r.u16()?;
        let mode = r.u16()?;
        let tb = if mode != 0 { 0x40 } else { 0x20 };
        let chars = r.take(width as usize * height as usize * tb)?.to_vec();
        r.end()?;
        Ok(Self {
            palette_path,
            width,
            height,
            mode,
            chars,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = b"VCHR".to_vec();
        o.extend_from_slice(&VERSION.to_le_bytes());
        put_path(&mut o, &self.palette_path);
        for v in [self.width, self.height, self.mode] {
            o.extend_from_slice(&v.to_le_bytes());
        }
        o.extend_from_slice(&self.chars);
        o
    }

    pub fn bpp(&self) -> usize {
        if self.mode != 0 {
            8
        } else {
            4
        }
    }

    /// The characters as a sheet `width` characters wide, with palette 0 of `pal`
    /// (a grey ramp without one); index 0 transparent.
    pub fn sheet(&self, pal: Option<&Vpal>) -> Image {
        let bpp = self.bpp();
        let n = if bpp == 4 { 16 } else { 256 };
        let colors = pal.map_or_else(|| gray(n), |p| p.colors.clone());
        let (w, h) = (self.width as usize, self.height as usize);
        let mut img = canvas(w * 8, h * 8);
        for t in 0..w * h {
            for y in 0..8 {
                for x in 0..8 {
                    let v = char_pixel(&self.chars, t, x, y, bpp).unwrap_or(0) as usize;
                    if v == 0 {
                        continue;
                    }
                    let px = colors
                        .get(v)
                        .map_or([255, 0, 255, 255], |&c| bgr555(c, 255));
                    put(&mut img, t % w * 8 + x, t / w * 8 + y, px);
                }
            }
        }
        img
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vpal {
    pub colors_per_palette: u16,
    pub palettes: u16,
    pub colors: Vec<u16>,
}

impl Vpal {
    pub fn parse(d: &[u8]) -> Result<Self> {
        header(d, b"VPAL")?;
        let mut r = Rd::at(d, 6, "VPAL");
        let colors_per_palette = r.u16()?;
        let palettes = r.u16()?;
        let colors = words(r.take(colors_per_palette as usize * palettes as usize * 2)?);
        r.end()?;
        Ok(Self {
            colors_per_palette,
            palettes,
            colors,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = b"VPAL".to_vec();
        for v in [VERSION, self.colors_per_palette, self.palettes] {
            o.extend_from_slice(&v.to_le_bytes());
        }
        for c in &self.colors {
            o.extend_from_slice(&c.to_le_bytes());
        }
        o
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vscr {
    pub chars_path: Vec<u8>,
    pub width: u16,
    pub height: u16,
    pub reserved: u16,
    pub entries: Vec<u16>,
}

impl Vscr {
    pub fn parse(d: &[u8]) -> Result<Self> {
        header(d, b"VSCR")?;
        let mut r = Rd::at(d, 6, "VSCR");
        let chars_path = path(r.take(0x80)?)?;
        let width = r.u16()?;
        let height = r.u16()?;
        let reserved = r.u16()?;
        let entries = words(r.take(width as usize * height as usize * 2)?);
        r.end()?;
        Ok(Self {
            chars_path,
            width,
            height,
            reserved,
            entries,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = b"VSCR".to_vec();
        o.extend_from_slice(&VERSION.to_le_bytes());
        put_path(&mut o, &self.chars_path);
        for v in [self.width, self.height, self.reserved] {
            o.extend_from_slice(&v.to_le_bytes());
        }
        for e in &self.entries {
            o.extend_from_slice(&e.to_le_bytes());
        }
        o
    }

    /// Compose the screen (text-BG entries: character 0–1023, flips, 4-bit palette);
    /// an 8bpp screen with a multi-palette 256-color palette uses extended palettes.
    /// Returns the image and the count of entries naming missing characters.
    pub fn render(&self, chars: &Vchr, pal: Option<&Vpal>) -> (Image, usize) {
        let bpp = chars.bpp();
        let colors = pal.map_or_else(|| gray(256), |p| p.colors.clone());
        let ext = pal.is_some_and(|p| p.colors_per_palette == 256 && p.palettes > 1);
        let n_chars = chars.chars.len() / (8 * bpp);
        let (w, h) = (self.width as usize, self.height as usize);
        let mut img = canvas(w * 8, h * 8);
        let mut missing = 0;
        for (i, &e) in self.entries.iter().enumerate() {
            let (t, hf, vf, p) = (
                (e & 0x3FF) as usize,
                e & 0x400 != 0,
                e & 0x800 != 0,
                (e >> 12) as usize,
            );
            if t >= n_chars {
                missing += 1;
                continue;
            }
            for y in 0..8 {
                for x in 0..8 {
                    let (sx, sy) = (if hf { 7 - x } else { x }, if vf { 7 - y } else { y });
                    let v = char_pixel(&chars.chars, t, sx, sy, bpp).unwrap_or(0) as usize;
                    if v == 0 {
                        continue;
                    }
                    let ci = match (bpp, ext) {
                        (4, _) => p * 16 + v,
                        (_, true) => p * 256 + v,
                        _ => v,
                    };
                    let px = colors
                        .get(ci)
                        .map_or([255, 0, 255, 255], |&c| bgr555(c, 255));
                    put(&mut img, i % w * 8 + x, i / w * 8 + y, px);
                }
            }
        }
        (img, missing)
    }
}
