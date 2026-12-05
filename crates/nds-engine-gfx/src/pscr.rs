//! `RCSP` (`.PSCR`) bitmaps and `FLAP` 8-bit planes: one engine's raw pixel files.
//!
//! Typed from the engine in our decompiles. Its resource dispatcher reads the first u32
//! of a loaded file and files it by magic: NITRO character, palette and screen files go
//! to their buckets, `RCSP` with the screens and `FLAP` into a bucket of its own. The
//! engine's bitmap constructor builds an `RCSP` in memory with the same 20-byte header
//! the files carry: `u16` width, `u16` height, a `u16` it is passed, the `u16` mode and
//! the `u32` pixel byte count, which is `width * height` for modes 1 and 3 and
//! `width * height * 2` for modes 0, 2 and 4 (other modes stop the program). The pixels
//! follow the header.
//!
//! ```text
//! RCSP: 'RCSP' u16 w  u16 h  u16 aux  u16 mode  u32 bytes  u32 0   pixels[bytes]  pad
//! FLAP: 'FLAP' u16 w  u16 h  u32 value                            pixels[w * h]  pad
//! ```
//!
//! Every corpus file is padded to a multiple of 4 after its pixels; the pad bytes are
//! kept as stored. The `FLAP` u32 is `w * h` or `2 * w * h` in the corpus and is kept
//! as stored. Two-byte `RCSP` pixels are drawn as BGR555 with bit 15 as opacity;
//! one-byte `RCSP` pixels and `FLAP` pixels are drawn as grey levels (no palette is
//! stored with them, and their meaning is not established).

#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;

use crate::error::{field, Error, Result};

pub const RCSP: &[u8; 4] = b"RCSP";
pub const FLAP: &[u8; 4] = b"FLAP";
const MAX_PIXELS: usize = 1 << 22;

fn u16at(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}

fn u32at(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

fn pad_ok(len: usize, pad: usize) -> bool {
    pad < 4 && (len + pad).is_multiple_of(4)
}

/// Bytes per `RCSP` pixel for `mode`, or `None` for a mode the constructor refuses.
pub fn bytes_per_pixel(mode: u16) -> Option<usize> {
    match mode {
        1 | 3 => Some(1),
        0 | 2 | 4 => Some(2),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rcsp {
    pub width: u16,
    pub height: u16,
    pub aux: u16,
    pub mode: u16,
    /// `u32 @ +0x10` as stored (0 in the corpus).
    pub reserved: u32,
    pub pixels: Vec<u8>,
    pub pad: Vec<u8>,
}

impl Rcsp {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= 20 && d.starts_with(RCSP)
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return Err(Error::BadMagic);
        }
        let (width, height, aux, mode) = (u16at(d, 4), u16at(d, 6), u16at(d, 8), u16at(d, 10));
        let bpp = bytes_per_pixel(mode).ok_or_else(|| field("RCSP mode", mode))?;
        let n = width as usize * height as usize;
        if n == 0 || n > MAX_PIXELS {
            return Err(field(
                "RCSP size",
                u32::from(width) << 16 | u32::from(height),
            ));
        }
        let bytes = u32at(d, 12) as usize;
        if bytes != n * bpp {
            return Err(field("RCSP pixel byte count", bytes as u64));
        }
        let end = 20 + bytes;
        if end > d.len() || !pad_ok(end, d.len() - end) {
            return Err(Error::Trailing {
                what: "RCSP pixels",
                len: d.len().saturating_sub(end),
            });
        }
        Ok(Self {
            width,
            height,
            aux,
            mode,
            reserved: u32at(d, 16),
            pixels: d[20..end].to_vec(),
            pad: d[end..].to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let bpp = bytes_per_pixel(self.mode).ok_or_else(|| field("RCSP mode", self.mode))?;
        let n = self.width as usize * self.height as usize * bpp;
        if self.pixels.len() != n || !pad_ok(20 + n, self.pad.len()) {
            return Err(Error::Decode(
                "RCSP: pixel or pad size does not match the header".into(),
            ));
        }
        let mut out = Vec::with_capacity(20 + n + self.pad.len());
        out.extend_from_slice(RCSP);
        for v in [self.width, self.height, self.aux, self.mode] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&(n as u32).to_le_bytes());
        out.extend_from_slice(&self.reserved.to_le_bytes());
        out.extend_from_slice(&self.pixels);
        out.extend_from_slice(&self.pad);
        Ok(out)
    }

    pub fn to_image(&self) -> Image {
        let (w, h) = (self.width as u32, self.height as u32);
        let rgba = if bytes_per_pixel(self.mode) == Some(2) {
            self.pixels
                .chunks_exact(2)
                .flat_map(|c| {
                    let v = u16::from_le_bytes([c[0], c[1]]);
                    formatkit_pixel::Pixel16Format::Bgr555(
                        formatkit_pixel::Alpha555Policy::TopBitAlpha,
                    )
                    .decode(v)
                })
                .collect()
        } else {
            grey(&self.pixels)
        };
        Image::new(w, h, rgba)
    }
}

fn grey(p: &[u8]) -> Vec<u8> {
    p.iter().flat_map(|&v| [v, v, v, 255]).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flap {
    pub width: u16,
    pub height: u16,
    /// `u32 @ +0x08` as stored.
    pub value: u32,
    pub pixels: Vec<u8>,
    pub pad: Vec<u8>,
}

impl Flap {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= 12 && d.starts_with(FLAP)
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return Err(Error::BadMagic);
        }
        let (width, height) = (u16at(d, 4), u16at(d, 6));
        let n = width as usize * height as usize;
        if n == 0 || n > MAX_PIXELS {
            return Err(field(
                "FLAP size",
                u32::from(width) << 16 | u32::from(height),
            ));
        }
        let end = 12 + n;
        if end > d.len() || !pad_ok(end, d.len() - end) {
            return Err(Error::Trailing {
                what: "FLAP pixels",
                len: d.len().saturating_sub(end),
            });
        }
        Ok(Self {
            width,
            height,
            value: u32at(d, 8),
            pixels: d[12..end].to_vec(),
            pad: d[end..].to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let n = self.width as usize * self.height as usize;
        if self.pixels.len() != n || !pad_ok(12 + n, self.pad.len()) {
            return Err(Error::Decode(
                "FLAP: pixel or pad size does not match the header".into(),
            ));
        }
        let mut out = Vec::with_capacity(12 + n + self.pad.len());
        out.extend_from_slice(FLAP);
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&self.value.to_le_bytes());
        out.extend_from_slice(&self.pixels);
        out.extend_from_slice(&self.pad);
        Ok(out)
    }

    pub fn to_image(&self) -> Image {
        Image::new(self.width as u32, self.height as u32, grey(&self.pixels))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rcsp_round_trips_both_pixel_sizes() {
        for (mode, pad) in [(4u16, 0usize), (3, 2)] {
            let bpp = bytes_per_pixel(mode).unwrap();
            let r = Rcsp {
                width: 3,
                height: 2,
                aux: 1,
                mode,
                reserved: 0,
                pixels: vec![0x80; 6 * bpp],
                pad: vec![0; pad],
            };
            let d = r.to_bytes().unwrap();
            assert_eq!(d.len() % 4, 0);
            assert_eq!(Rcsp::parse(&d).unwrap(), r);
            assert_eq!(r.to_image().rgba.len(), 6 * 4);
        }
        let d = Rcsp {
            width: 2,
            height: 2,
            aux: 0,
            mode: 4,
            reserved: 0,
            pixels: vec![0; 8],
            pad: vec![],
        }
        .to_bytes()
        .unwrap();
        assert!(Rcsp::parse(&d[..d.len() - 1]).is_err());
        let mut m = d.clone();
        m[10] = 5;
        assert!(Rcsp::parse(&m).is_err());
    }

    #[test]
    fn flap_round_trips() {
        let f = Flap {
            width: 3,
            height: 3,
            value: 9,
            pixels: (0..9).collect(),
            pad: vec![0; 3],
        };
        let d = f.to_bytes().unwrap();
        assert_eq!(Flap::parse(&d).unwrap(), f);
        let mut long = d.clone();
        long.extend_from_slice(&[0; 4]);
        assert!(Flap::parse(&long).is_err());
    }
}
