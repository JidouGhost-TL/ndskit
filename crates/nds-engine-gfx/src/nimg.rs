//! `NIMG` (`.img`): a chunked direct-color image.
//!
//! Typed from the retail reader: a header check that compares `NIMG` and `IHDR` and
//! dispatches on the IHDR pixel type to one of three image classes; each class takes
//! width and height from IHDR and either reads `width * height * bytes-per-pixel` raw
//! bytes (`IPXL`) or reads `chunk_size` bytes and runs the SDK LZ77 uncompressor on
//! them (`CPXL`, the tag compared as `IPXL - 6`).
//!
//! ```text
//! 0x00 'NIMG'  u32 size   (stored as len-8, or as the size the file would have uncompressed)
//! 0x08 'IHDR'  u32 12     (not read)
//! 0x10 u32 type           0 = BGR555 + bit-15 alpha, 1 = RGBA8888, 2 = 8-bit luminance
//! 0x14 u32 width, 0x18 u32 height
//! 0x1C 'IPXL'|'CPXL'  u32 chunk_size (= len-36)  payload to the end of the file
//! ```
//!
//! There is no palette chunk; each type carries its colors directly. The compressed
//! payload is kept as stored, so the write is exact.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;

use crate::error::{field, Error, Result};
use crate::rd::Rd;

pub const MAGIC: &[u8; 4] = b"NIMG";

/// The IHDR pixel type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelType {
    /// u16 BGR555, bit 15 set = opaque.
    Bgr555A1,
    /// u32 bytes R, G, B, A.
    Rgba8888,
    /// u8 luminance, opaque.
    L8,
}

impl PixelType {
    pub fn code(self) -> u32 {
        self as u32
    }
    pub fn bytes(self) -> usize {
        match self {
            PixelType::Bgr555A1 => 2,
            PixelType::Rgba8888 => 4,
            PixelType::L8 => 1,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            PixelType::Bgr555A1 => "bgr555a1",
            PixelType::Rgba8888 => "rgba8888",
            PixelType::L8 => "l8",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pixels {
    /// `IPXL`: raw pixels.
    Raw(Vec<u8>),
    /// `CPXL`: an SDK LZ77 stream, as stored.
    Compressed(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nimg {
    /// The `NIMG` size field as stored (see the module docs).
    pub size: u32,
    pub ihdr_len: u32,
    pub pixel_type: PixelType,
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels,
}

impl Nimg {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let mut r = Rd::new(data, "NIMG");
        if &r.tag()? != MAGIC {
            return Err(Error::BadMagic);
        }
        let size = r.u32()?;
        if &r.tag()? != b"IHDR" {
            return Err(field("IHDR tag", 0u32));
        }
        let ihdr_len = r.u32()?;
        if ihdr_len != 12 {
            return Err(field("IHDR length", ihdr_len));
        }
        let pixel_type = match r.u32()? {
            0 => PixelType::Bgr555A1,
            1 => PixelType::Rgba8888,
            2 => PixelType::L8,
            t => return Err(field("pixel type", t)),
        };
        let width = r.u32()?;
        let height = r.u32()?;
        let tag = r.tag()?;
        let chunk = r.u32()? as usize;
        let payload = r.take(chunk)?.to_vec();
        r.end()?;
        let want = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(pixel_type.bytes()))
            .ok_or(field("image size", width as u64 * height as u64))?;
        let pixels = match &tag {
            b"IPXL" => {
                if payload.len() != want {
                    return Err(field("IPXL size", payload.len() as u64));
                }
                Pixels::Raw(payload)
            }
            b"CPXL" => Pixels::Compressed(payload),
            _ => return Err(field("pixel chunk tag", u32::from_le_bytes(tag))),
        };
        let len = data.len() as u32;
        if size != len - 8 && size != 28 + want as u32 {
            return Err(field("NIMG size", size));
        }
        Ok(Self {
            size,
            ihdr_len,
            pixel_type,
            width,
            height,
            pixels,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = Vec::new();
        o.extend_from_slice(MAGIC);
        o.extend_from_slice(&self.size.to_le_bytes());
        o.extend_from_slice(b"IHDR");
        for v in [
            self.ihdr_len,
            self.pixel_type.code(),
            self.width,
            self.height,
        ] {
            o.extend_from_slice(&v.to_le_bytes());
        }
        let (tag, p) = match &self.pixels {
            Pixels::Raw(p) => (b"IPXL", p),
            Pixels::Compressed(p) => (b"CPXL", p),
        };
        o.extend_from_slice(tag);
        o.extend_from_slice(&(p.len() as u32).to_le_bytes());
        o.extend_from_slice(p);
        o
    }

    /// Whether the size field holds the uncompressed file size instead of `len - 8`.
    pub fn size_is_decoded(&self) -> bool {
        self.size as usize != self.to_bytes().len() - 8
    }

    /// The raw pixel bytes (decompressed for `CPXL`; the stream must decode to exactly
    /// `width * height * bytes-per-pixel` and use the whole payload).
    pub fn pixel_bytes(&self) -> Result<Vec<u8>> {
        let want = self.width as usize * self.height as usize * self.pixel_type.bytes();
        match &self.pixels {
            Pixels::Raw(p) => Ok(p.clone()),
            Pixels::Compressed(c) => {
                let d = nds_compress::decode(c, want.max(1))
                    .map_err(|e| Error::Decode(format!("CPXL: {e}")))?;
                if d.bytes.len() != want {
                    return Err(Error::Decode(format!(
                        "CPXL decodes to {} bytes, expected {want}",
                        d.bytes.len()
                    )));
                }
                if d.consumed != c.len() {
                    return Err(Error::Trailing {
                        what: "CPXL stream",
                        len: c.len() - d.consumed,
                    });
                }
                Ok(d.bytes)
            }
        }
    }

    pub fn to_image(&self) -> Result<Image> {
        let p = self.pixel_bytes()?;
        let rgba: Vec<u8> = match self.pixel_type {
            PixelType::Bgr555A1 => p
                .chunks_exact(2)
                .flat_map(|c| {
                    let v = u16::from_le_bytes([c[0], c[1]]);
                    let e = |s: u16| {
                        let x = ((v >> s) & 31) as u8;
                        x << 3 | x >> 2
                    };
                    [e(0), e(5), e(10), if v & 0x8000 != 0 { 255 } else { 0 }]
                })
                .collect(),
            PixelType::Rgba8888 => p,
            PixelType::L8 => p.iter().flat_map(|&l| [l, l, l, 255]).collect(),
        };
        Ok(Image::new(self.width, self.height, rgba))
    }
}
