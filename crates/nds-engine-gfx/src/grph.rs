//! `GRPH` (`.dat`): a NITRO-framed graphics file of palette, animation and image blocks.
//!
//! Typed from the retail Image/Palette/Animation classes: the program fetches blocks by
//! index (first block at `headerSize`, each next one at the previous plus its size,
//! `dataBlocks` of them), takes block 0 as the palette and block 1 as the animation
//! table, and treats the rest as image objects; the only kind compare is against
//! `GIMG`. An image block is laid out exactly like the in-memory image object.
//!
//! ```text
//! file: 'GRPH' 0xFEFF 0x0100 u32 fileSize u16 16 u16 blocks; blocks; zero slack to fileSize
//! GPAL: u16 colors_per_palette u16 palettes u16 first_index u16 slot; BGR555 colors
//!       (pixel value v draws color v - first_index; 0 is transparent)
//! GANM: u32 count u16 max_pieces u16 char_bytes u32 char_bytes_all;
//!       count x {u32 id, u32 frames_offset, u8 frames, u8 loop, u16 first_image};
//!       frames x {s16 x, s16 y, u16 w, u16 h, u16 duration, u16 unknown, u32 char_offset}
//! GIMG: u16 width u16 height u16 stride u8 format (bit 7 = run-length compressed)
//!       u8 bpp; pixels (stride*height, or an SDK run-length stream plus 0-3 zero bytes)
//!       format 0x14 = composite: u32 0x10+8n, u32 width, u32 height, u32 n,
//!       n x {u32 attr0|attr1<<16, u32 attr2}, then n nested GIMG objects
//! ```
//!
//! Formats the program knows: 1/5/0xE 4bpp, 0xD 2bpp, 2/0xA/0xB/0xF/0x11/0x12 8bpp
//! linear, 6 8bpp in 8×8 characters, 3/7/8/9/0xC/0x10 16-bit, 4/0x13 32-bit, 0x14
//! composite. The renderer draws the 8bpp ones (the only ones the files use).
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;

use crate::error::{field, Error, Result};
use crate::rd::Rd;
use crate::texel::{bgr555, canvas, put, words};

pub const MAGIC: &[u8; 4] = b"GRPH";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpal {
    pub colors_per_palette: u16,
    pub palettes: u16,
    pub first_index: u16,
    pub slot: u16,
    pub colors: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub x: i16,
    pub y: i16,
    pub w: u16,
    pub h: u16,
    pub duration: u16,
    pub unknown: u16,
    pub char_offset: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anim {
    pub id: u32,
    pub frames_offset: u32,
    pub looped: u8,
    pub first_image: u16,
    pub frames: Vec<Frame>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ganm {
    pub max_pieces: u16,
    pub char_bytes: u16,
    pub char_bytes_all: u32,
    pub anims: Vec<Anim>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pixels {
    Raw(Vec<u8>),
    /// An SDK run-length stream as stored (with its zero padding).
    RunLength(Vec<u8>),
    /// OAM pieces (`attr0 | attr1 << 16`, `attr2`) and their images.
    Composite {
        pieces: Vec<(u32, u32)>,
        images: Vec<Gimg>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gimg {
    pub width: u16,
    pub height: u16,
    pub stride: u16,
    /// Format without the compression bit.
    pub format: u8,
    pub bpp: u8,
    pub pixels: Pixels,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Gpal(Gpal),
    Ganm(Ganm),
    Gimg(Gimg),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grph {
    pub version: u16,
    pub blocks: Vec<Block>,
    /// Zero bytes after the last block (to a 512-byte file size).
    pub slack: usize,
}

/// `(bpp, stride numerator / denominator)` per known format.
fn format_bpp(f: u8) -> Option<u8> {
    Some(match f {
        1 | 5 | 0xE => 4,
        0xD => 2,
        2 | 6 | 0xA | 0xB | 0xF | 0x11 | 0x12 => 8,
        3 | 7 | 8 | 9 | 0xC | 0x10 => 16,
        4 | 0x13 => 32,
        _ => return None,
    })
}

/// OBJ sizes by shape (attr0 bits 14–15) and size (attr1 bits 14–15).
const OBJ: [[(usize, usize); 4]; 3] = [
    [(8, 8), (16, 16), (32, 32), (64, 64)],
    [(16, 8), (32, 8), (32, 16), (64, 32)],
    [(8, 16), (8, 32), (16, 32), (32, 64)],
];

fn block_header(r: &mut Rd, kind: &[u8; 4]) -> Result<usize> {
    if &r.tag()? != kind {
        return Err(field("block kind", 0u32));
    }
    Ok(r.u32()? as usize)
}

impl Gpal {
    fn parse(b: &[u8]) -> Result<Self> {
        let mut r = Rd::new(b, "GPAL");
        block_header(&mut r, b"GPAL")?;
        let colors_per_palette = r.u16()?;
        let palettes = r.u16()?;
        let first_index = r.u16()?;
        let slot = r.u16()?;
        let colors = words(r.take(colors_per_palette as usize * palettes as usize * 2)?);
        r.end()?;
        Ok(Self {
            colors_per_palette,
            palettes,
            first_index,
            slot,
            colors,
        })
    }

    fn write(&self, o: &mut Vec<u8>) {
        o.extend_from_slice(b"GPAL");
        o.extend_from_slice(&(16 + 2 * self.colors.len() as u32).to_le_bytes());
        for v in [
            self.colors_per_palette,
            self.palettes,
            self.first_index,
            self.slot,
        ] {
            o.extend_from_slice(&v.to_le_bytes());
        }
        for c in &self.colors {
            o.extend_from_slice(&c.to_le_bytes());
        }
    }

    /// RGBA for pixel value `v` (0 transparent); `None` outside the palette.
    pub fn color(&self, v: u8) -> Option<[u8; 4]> {
        if v == 0 {
            return Some([0, 0, 0, 0]);
        }
        let i = (v as usize).checked_sub(self.first_index as usize)?;
        self.colors.get(i).map(|&c| bgr555(c, 255))
    }
}

impl Ganm {
    fn parse(b: &[u8]) -> Result<Self> {
        let mut r = Rd::new(b, "GANM");
        block_header(&mut r, b"GANM")?;
        let n = r.u32()? as usize;
        let max_pieces = r.u16()?;
        let char_bytes = r.u16()?;
        let char_bytes_all = r.u32()?;
        let mut heads = Vec::new();
        for _ in 0..n {
            heads.push((r.u32()?, r.u32()?, r.u8()?, r.u8()?, r.u16()?));
        }
        let mut anims = Vec::new();
        for (id, frames_offset, count, looped, first_image) in heads {
            if frames_offset as usize != r.pos() {
                return Err(field("GANM frame table offset", frames_offset));
            }
            let mut frames = Vec::new();
            for _ in 0..count {
                frames.push(Frame {
                    x: r.u16()? as i16,
                    y: r.u16()? as i16,
                    w: r.u16()?,
                    h: r.u16()?,
                    duration: r.u16()?,
                    unknown: r.u16()?,
                    char_offset: r.u32()?,
                });
            }
            anims.push(Anim {
                id,
                frames_offset,
                looped,
                first_image,
                frames,
            });
        }
        r.end()?;
        Ok(Self {
            max_pieces,
            char_bytes,
            char_bytes_all,
            anims,
        })
    }

    fn write(&self, o: &mut Vec<u8>) {
        let start = o.len();
        o.extend_from_slice(b"GANM\0\0\0\0");
        o.extend_from_slice(&(self.anims.len() as u32).to_le_bytes());
        o.extend_from_slice(&self.max_pieces.to_le_bytes());
        o.extend_from_slice(&self.char_bytes.to_le_bytes());
        o.extend_from_slice(&self.char_bytes_all.to_le_bytes());
        for a in &self.anims {
            o.extend_from_slice(&a.id.to_le_bytes());
            o.extend_from_slice(&a.frames_offset.to_le_bytes());
            o.extend_from_slice(&[a.frames.len() as u8, a.looped]);
            o.extend_from_slice(&a.first_image.to_le_bytes());
        }
        for f in self.anims.iter().flat_map(|a| &a.frames) {
            for v in [f.x as u16, f.y as u16, f.w, f.h, f.duration, f.unknown] {
                o.extend_from_slice(&v.to_le_bytes());
            }
            o.extend_from_slice(&f.char_offset.to_le_bytes());
        }
        let size = (o.len() - start) as u32;
        o[start + 4..start + 8].copy_from_slice(&size.to_le_bytes());
    }
}

impl Gimg {
    /// Parse one image object from the start of `b`; returns it and its size.
    fn parse(b: &[u8]) -> Result<(Self, usize)> {
        let size = crate::rd::u32_at(b, 4).ok_or(field("GIMG header", 0u32))? as usize;
        if size < 16 || size > b.len() {
            return Err(field("GIMG size", size as u32));
        }
        let b = &b[..size];
        let mut r = Rd::new(b, "GIMG");
        block_header(&mut r, b"GIMG")?;
        let width = r.u16()?;
        let height = r.u16()?;
        let stride = r.u16()?;
        let fm = r.u8()?;
        let bpp = r.u8()?;
        let (format, rl) = (fm & 0x7F, fm & 0x80 != 0);
        let pixels = if format == 0x14 {
            if rl || stride != 0 {
                return Err(field("composite flags", fm));
            }
            let off = r.u32()? as usize;
            let w = r.u32()?;
            let h = r.u32()?;
            let n = r.u32()? as usize;
            if off != 0x10 + 8 * n || (w, h) != (width as u32, height as u32) {
                return Err(field("composite header", off as u32));
            }
            let pieces = (0..n)
                .map(|_| Ok((r.u32()?, r.u32()?)))
                .collect::<Result<Vec<_>>>()?;
            let mut images = Vec::with_capacity(n);
            for _ in 0..n {
                let (s, len) = Gimg::parse(&b[r.pos()..])?;
                if s.format == 0x14 {
                    return Err(field("nested composite", 0x14u32));
                }
                let _ = r.take(len)?;
                images.push(s);
            }
            r.end()?;
            Pixels::Composite { pieces, images }
        } else {
            let want_bpp = format_bpp(format).ok_or(field("GIMG format", format))?;
            if bpp != want_bpp || stride as usize != width as usize * bpp as usize / 8 {
                return Err(field("GIMG bpp/stride", bpp));
            }
            let raw = r.rest();
            let want = stride as usize * height as usize;
            if rl {
                let d = nds_compress::decode(raw, want.max(1))
                    .map_err(|e| Error::Decode(format!("GIMG run-length: {e}")))?;
                let pad = &raw[d.consumed..];
                if raw[0] != 0x30
                    || d.bytes.len() != want
                    || pad.len() >= 4
                    || pad.iter().any(|&b| b != 0)
                {
                    return Err(field("GIMG run-length stream", raw.len() as u32));
                }
                Pixels::RunLength(raw.to_vec())
            } else {
                if raw.len() != want {
                    return Err(field("GIMG pixel size", raw.len() as u32));
                }
                Pixels::Raw(raw.to_vec())
            }
        };
        Ok((
            Self {
                width,
                height,
                stride,
                format,
                bpp,
                pixels,
            },
            size,
        ))
    }

    fn write(&self, o: &mut Vec<u8>) {
        let start = o.len();
        o.extend_from_slice(b"GIMG\0\0\0\0");
        for v in [self.width, self.height, self.stride] {
            o.extend_from_slice(&v.to_le_bytes());
        }
        let rl = matches!(self.pixels, Pixels::RunLength(_));
        o.extend_from_slice(&[self.format | if rl { 0x80 } else { 0 }, self.bpp]);
        match &self.pixels {
            Pixels::Raw(p) | Pixels::RunLength(p) => o.extend_from_slice(p),
            Pixels::Composite { pieces, images } => {
                let n = pieces.len() as u32;
                for v in [0x10 + 8 * n, self.width as u32, self.height as u32, n] {
                    o.extend_from_slice(&v.to_le_bytes());
                }
                for (a, b) in pieces {
                    o.extend_from_slice(&a.to_le_bytes());
                    o.extend_from_slice(&b.to_le_bytes());
                }
                for s in images {
                    s.write(o);
                }
            }
        }
        let size = (o.len() - start) as u32;
        o[start + 4..start + 8].copy_from_slice(&size.to_le_bytes());
    }

    pub fn is_compressed(&self) -> bool {
        matches!(self.pixels, Pixels::RunLength(_))
    }

    /// Pixel bytes (decompressed); `None` for a composite.
    pub fn pixel_bytes(&self) -> Option<Vec<u8>> {
        match &self.pixels {
            Pixels::Raw(p) => Some(p.clone()),
            Pixels::RunLength(s) => nds_compress::decode(s, usize::MAX >> 1)
                .ok()
                .map(|d| d.bytes),
            Pixels::Composite { .. } => None,
        }
    }

    /// Pixel value at (`x`, `y`) of an 8bpp image.
    fn index_grid(&self) -> Result<Vec<u8>> {
        let p = self
            .pixel_bytes()
            .ok_or(field("composite piece", 0x14u32))?;
        let (w, h) = (self.width as usize, self.height as usize);
        match self.format {
            6 => {
                let tw = w / 8;
                Ok((0..w * h)
                    .map(|i| {
                        let (x, y) = (i % w, i / w);
                        p[((y >> 3) * tw + (x >> 3)) * 64 + (y & 7) * 8 + (x & 7)]
                    })
                    .collect())
            }
            2 | 0xA | 0xB | 0xF | 0x11 | 0x12 => Ok((0..w * h)
                .map(|i| p[i / w * self.stride as usize + i % w])
                .collect()),
            f => Err(Error::Decode(format!("GIMG format {f:#x} is not drawn"))),
        }
    }

    /// Draw with `pal`; returns the image and the count of pixels outside the palette
    /// (drawn opaque magenta).
    pub fn render(&self, pal: &Gpal) -> Result<(Image, usize)> {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut img = canvas(w, h);
        let mut missing = 0;
        let mut draw = |img: &mut Image, s: &Gimg, ox: usize, oy: usize| -> Result<()> {
            let g = s.index_grid()?;
            let sw = s.width as usize;
            for (i, &v) in g.iter().enumerate() {
                if v == 0 {
                    continue;
                }
                let px = pal.color(v).unwrap_or_else(|| {
                    missing += 1;
                    [255, 0, 255, 255]
                });
                put(img, ox + i % sw, oy + i / sw, px);
            }
            Ok(())
        };
        match &self.pixels {
            Pixels::Composite { pieces, images } => {
                for (&(a01, _), s) in pieces.iter().zip(images) {
                    let (a0, a1) = (a01 & 0xFFFF, a01 >> 16);
                    let shape = (a0 >> 14) as usize;
                    let (pw, ph) = *OBJ
                        .get(shape)
                        .ok_or(field("OBJ shape", shape as u32))?
                        .get((a1 >> 14) as usize)
                        .unwrap();
                    if (pw, ph) != (s.width as usize, s.height as usize) {
                        return Err(field("piece size", s.width));
                    }
                    draw(&mut img, s, (a1 & 0x1FF) as usize, (a0 & 0xFF) as usize)?;
                }
            }
            _ => draw(&mut img, self, 0, 0)?,
        }
        Ok((img, missing))
    }
}

impl Grph {
    pub fn parse(d: &[u8]) -> Result<Self> {
        let mut r = Rd::new(d, "GRPH header");
        if &r.tag()? != MAGIC {
            return Err(Error::BadMagic);
        }
        let bom = r.u16()?;
        let version = r.u16()?;
        let fs = r.u32()? as usize;
        let hs = r.u16()?;
        let n = r.u16()?;
        if bom != 0xFEFF || version != 0x0100 || hs != 16 {
            return Err(field("GRPH header", bom));
        }
        if fs != d.len() {
            return Err(field("fileSize", fs as u32));
        }
        let mut blocks = Vec::new();
        let mut o = 16;
        for i in 0..n {
            let size = crate::rd::u32_at(d, o + 4).ok_or(field("block header", o as u32))? as usize;
            if size < 8 || o + size > fs {
                return Err(field("block size", size as u32));
            }
            let b = &d[o..o + size];
            blocks.push(match (&b[..4], i) {
                (b"GPAL", 0) => Block::Gpal(Gpal::parse(b)?),
                (b"GANM", 1) => Block::Ganm(Ganm::parse(b)?),
                (b"GIMG", i) if i > 0 => {
                    let (g, len) = Gimg::parse(b)?;
                    if len != size {
                        return Err(field("GIMG size", len as u32));
                    }
                    Block::Gimg(g)
                }
                _ => return Err(field("block order", i)),
            });
            o += size;
        }
        let slack = fs - o;
        if d[o..].iter().any(|&b| b != 0)
            || (slack > 0 && (slack >= 512 || !fs.is_multiple_of(512)))
        {
            return Err(field("slack", slack as u32));
        }
        Ok(Self {
            version,
            blocks,
            slack,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = MAGIC.to_vec();
        o.extend_from_slice(&0xFEFFu16.to_le_bytes());
        o.extend_from_slice(&self.version.to_le_bytes());
        o.extend_from_slice(&[0; 4]);
        o.extend_from_slice(&16u16.to_le_bytes());
        o.extend_from_slice(&(self.blocks.len() as u16).to_le_bytes());
        for b in &self.blocks {
            match b {
                Block::Gpal(p) => p.write(&mut o),
                Block::Ganm(a) => a.write(&mut o),
                Block::Gimg(g) => g.write(&mut o),
            }
        }
        o.resize(o.len() + self.slack, 0);
        let n = o.len() as u32;
        o[8..12].copy_from_slice(&n.to_le_bytes());
        o
    }

    pub fn palette(&self) -> Option<&Gpal> {
        match self.blocks.first() {
            Some(Block::Gpal(p)) => Some(p),
            _ => None,
        }
    }

    pub fn animations(&self) -> Option<&Ganm> {
        self.blocks.iter().find_map(|b| match b {
            Block::Ganm(a) => Some(a),
            _ => None,
        })
    }

    pub fn images(&self) -> impl Iterator<Item = &Gimg> {
        self.blocks.iter().filter_map(|b| match b {
            Block::Gimg(g) => Some(g),
            _ => None,
        })
    }
}
