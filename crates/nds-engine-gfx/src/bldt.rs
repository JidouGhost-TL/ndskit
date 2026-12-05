//! `BLDT` (`.dscr`, `.dsbr`, `.dsir`, `.dsdr`, `.dsar`, `.dsor`, …): one engine's file
//! wrapper and the 2D bodies it carries.
//!
//! Typed from the retail loader and the code that uses each body: the loader reads 8
//! bytes and compares the first word with `BLDT`; when bit 31 of the second word is set
//! the body is an SDK LZ77 stream of `word & 0x3FFFFF` bytes, decompressed in place,
//! otherwise the body is the rest of the file. Nothing in the file says what the body
//! is: the program loads palette, characters and screen by fixed file ids and hands each
//! to its uploader, so the kind comes from the extension.
//!
//! ```text
//! container: 'BLDT' u32 (0 | 0x80000000 | size), body or LZ77 stream (+0-7 zero bytes)
//! dscr palette:    u32 bytes, u32 0, u32 0, u32 0, BGR555 colors
//!                  (the allocator takes 16- or 256-color slots)
//! dsbr screen:     u32 screen_bytes, u32 extra_bytes, u16 width, u16 height (cells), u32 0,
//!                  text-BG entries, extra (none, or one byte per cell)
//!                  (the uploader copies 32x32 blocks, adding a character base and palette)
//! dsir characters: u32 char_bytes, u8 sheet_w, u8 sheet_h, u8 mode, u8 aux, characters
//!                  (uploaded as is from body+8; mode bit 0 = 8bpp; bit 1 = each sprite's
//!                  characters stored as a row-major bitmap, known from the files only)
//! dsdr:            the dsir header with mode 5 (16-bit sprite data), kept as bytes
//! dsar sprites:    u32 offsets of frames, transforms, cells, sprite entries, affine;
//!                  animations {u16 first_frame, u16 attr, u16 frames, u16 0} to the frames;
//!                  frames {u16 cell (0xFFFF none), u16 duration, u16 transform, u16};
//!                  transforms {i16 dx, i16 dy, i32 sx, i32 sy, i16 rotation, u16};
//!                  cells {u16 first entry, u8 count, u8}; entries {i16 x, i16 y,
//!                  u16 character (32-byte units), u16 attr (shape 0-1, size 2-3,
//!                  palette 4-7, 8bpp 8, h-flip 9, v-flip 10, …), u16 slot, u16 affine};
//!                  affine {i32 sx, i32 sy, i16 rotation, u16} to the end
//! dsor palette animation: u32 n, u32 0xC, u32 0xC+4n, n record offsets; records
//!                  {u16 keys, u16 color_bytes, u16 first_color, u16 stride} then keys
//!                  {u32 duration, colors, zero padding to stride} (from the files only)
//! ```
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;

use crate::error::{field, Error, Result};
use crate::rd::Rd;
use crate::texel::{bgr555, canvas, char_pixel, gray, put, words};

pub const MAGIC: &[u8; 4] = b"BLDT";

/// The wrapper: plain or LZ77 body (possibly a BLDT again).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bldt {
    /// The size word as stored.
    pub word: u32,
    /// The LZ77 stream with its zero tail, as stored (compressed files).
    pub stream: Option<Vec<u8>>,
    /// The body (decompressed).
    pub body: Vec<u8>,
}

impl Bldt {
    pub fn parse(d: &[u8]) -> Result<Self> {
        let mut r = Rd::new(d, "BLDT");
        if &r.tag()? != MAGIC {
            return Err(Error::BadMagic);
        }
        let word = r.u32()?;
        let rest = r.rest();
        if word & 0x8000_0000 == 0 {
            if word != 0 {
                return Err(field("BLDT size word", word));
            }
            return Ok(Self {
                word,
                stream: None,
                body: rest.to_vec(),
            });
        }
        if word & 0x7FC0_0000 != 0 || rest.first() != Some(&0x10) {
            return Err(field("BLDT compressed size word", word));
        }
        let size = (word & 0x3F_FFFF) as usize;
        let out = nds_compress::decode(rest, size.max(1))
            .map_err(|e| Error::Decode(format!("BLDT LZ77: {e}")))?;
        let tail = &rest[out.consumed..];
        if out.bytes.len() != size || tail.len() > 7 || tail.iter().any(|&b| b != 0) {
            return Err(field("BLDT LZ77 stream", out.bytes.len() as u32));
        }
        Ok(Self {
            word,
            stream: Some(rest.to_vec()),
            body: out.bytes,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = MAGIC.to_vec();
        o.extend_from_slice(&self.word.to_le_bytes());
        o.extend_from_slice(self.stream.as_ref().unwrap_or(&self.body));
        o
    }

    /// The innermost body (a body that is itself a BLDT file is unwrapped).
    pub fn inner(&self) -> Result<(Vec<u8>, bool)> {
        if self.body.starts_with(MAGIC) {
            Ok((Bldt::parse(&self.body)?.body, true))
        } else {
            Ok((self.body.clone(), false))
        }
    }
}

/// Body kinds, by extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Palette,
    Screen,
    Characters,
    Direct,
    Sprites,
    PaletteAnimation,
    Other,
}

impl Kind {
    pub fn from_ext(ext: &str) -> Self {
        match ext.to_ascii_lowercase().as_str() {
            "dscr" => Kind::Palette,
            "dsbr" => Kind::Screen,
            "dsir" => Kind::Characters,
            "dsdr" => Kind::Direct,
            "dsar" => Kind::Sprites,
            "dsor" => Kind::PaletteAnimation,
            _ => Kind::Other,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Palette => "palette",
            Kind::Screen => "screen",
            Kind::Characters => "characters",
            Kind::Direct => "direct",
            Kind::Sprites => "sprites",
            Kind::PaletteAnimation => "palette-animation",
            Kind::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    pub colors: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen {
    pub width: u16,
    pub height: u16,
    pub entries: Vec<u16>,
    /// One byte per cell, or empty.
    pub extra: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Characters {
    pub sheet_w: u8,
    pub sheet_h: u8,
    pub mode: u8,
    pub aux: u8,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Animation {
    pub first_frame: u16,
    pub attr: u16,
    pub frames: u16,
    pub pad: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpriteFrame {
    pub cell: u16,
    pub duration: u16,
    pub transform: u16,
    pub unknown: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transform {
    pub dx: i16,
    pub dy: i16,
    pub sx: i32,
    pub sy: i32,
    pub rotation: i16,
    pub pad: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub first: u16,
    pub count: u8,
    pub pad: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub x: i16,
    pub y: i16,
    pub character: u16,
    pub attr: u16,
    pub slot: u16,
    pub affine: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Affine {
    pub sx: i32,
    pub sy: i32,
    pub rotation: i16,
    pub pad: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sprites {
    pub animations: Vec<Animation>,
    pub frames: Vec<SpriteFrame>,
    pub transforms: Vec<Transform>,
    pub cells: Vec<Cell>,
    pub entries: Vec<Entry>,
    pub affine: Vec<Affine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteKey {
    pub duration: u32,
    pub colors: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteTrack {
    pub first_color: u16,
    pub color_bytes: u16,
    pub keys: Vec<PaletteKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteAnimation {
    pub tracks: Vec<PaletteTrack>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Palette(Palette),
    Screen(Screen),
    /// `dsir`, and `dsdr` (mode 5).
    Characters(Characters),
    Sprites(Sprites),
    PaletteAnimation(PaletteAnimation),
    Other(Vec<u8>),
}

fn span<T>(
    b: &[u8],
    a: usize,
    e: usize,
    size: usize,
    what: &'static str,
    f: impl Fn(&mut Rd) -> Result<T>,
) -> Result<Vec<T>> {
    if a > e || e > b.len() || !(e - a).is_multiple_of(size) {
        return Err(field(what, (e - a) as u32));
    }
    let mut r = Rd::at(&b[..e], a, what);
    (0..(e - a) / size).map(|_| f(&mut r)).collect()
}

impl Body {
    pub fn parse(kind: Kind, b: &[u8]) -> Result<Self> {
        let mut r = Rd::new(b, "BLDT body");
        Ok(match kind {
            Kind::Palette => {
                let n = r.u32()?;
                if r.u32()? != 0 || r.u32()? != 0 || r.u32()? != 0 || n % 2 != 0 {
                    return Err(field("dscr header", n));
                }
                let colors = words(r.take(n as usize)?);
                r.end()?;
                Body::Palette(Palette { colors })
            }
            Kind::Screen => {
                let sb = r.u32()? as usize;
                let eb = r.u32()? as usize;
                let width = r.u16()?;
                let height = r.u16()?;
                let z = r.u32()?;
                let n = width as usize * height as usize;
                if z != 0 || sb != n * 2 || (eb != 0 && eb != n) {
                    return Err(field("dsbr header", sb as u32));
                }
                let entries = words(r.take(sb)?);
                let extra = r.take(eb)?.to_vec();
                r.end()?;
                Body::Screen(Screen {
                    width,
                    height,
                    entries,
                    extra,
                })
            }
            Kind::Characters | Kind::Direct => {
                let n = r.u32()? as usize;
                let sheet_w = r.u8()?;
                let sheet_h = r.u8()?;
                let mode = r.u8()?;
                let aux = r.u8()?;
                let data = r.take(n)?.to_vec();
                r.end()?;
                Body::Characters(Characters {
                    sheet_w,
                    sheet_h,
                    mode,
                    aux,
                    data,
                })
            }
            Kind::Sprites => Body::Sprites(Sprites::parse(b)?),
            Kind::PaletteAnimation => Body::PaletteAnimation(PaletteAnimation::parse(b)?),
            Kind::Other => Body::Other(b.to_vec()),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = Vec::new();
        match self {
            Body::Palette(p) => {
                o.extend_from_slice(&(p.colors.len() as u32 * 2).to_le_bytes());
                o.extend_from_slice(&[0; 12]);
                p.colors
                    .iter()
                    .for_each(|c| o.extend_from_slice(&c.to_le_bytes()));
            }
            Body::Screen(s) => {
                o.extend_from_slice(&(s.entries.len() as u32 * 2).to_le_bytes());
                o.extend_from_slice(&(s.extra.len() as u32).to_le_bytes());
                o.extend_from_slice(&s.width.to_le_bytes());
                o.extend_from_slice(&s.height.to_le_bytes());
                o.extend_from_slice(&[0; 4]);
                s.entries
                    .iter()
                    .for_each(|e| o.extend_from_slice(&e.to_le_bytes()));
                o.extend_from_slice(&s.extra);
            }
            Body::Characters(c) => {
                o.extend_from_slice(&(c.data.len() as u32).to_le_bytes());
                o.extend_from_slice(&[c.sheet_w, c.sheet_h, c.mode, c.aux]);
                o.extend_from_slice(&c.data);
            }
            Body::Sprites(s) => s.write(&mut o),
            Body::PaletteAnimation(p) => p.write(&mut o),
            Body::Other(b) => o.extend_from_slice(b),
        }
        o
    }
}

impl Sprites {
    fn parse(b: &[u8]) -> Result<Self> {
        let mut r = Rd::new(b, "dsar header");
        let off: Vec<usize> = (0..5)
            .map(|_| r.u32().map(|v| v as usize))
            .collect::<Result<_>>()?;
        let animations = span(b, 0x14, off[0], 8, "dsar animations", |r| {
            Ok(Animation {
                first_frame: r.u16()?,
                attr: r.u16()?,
                frames: r.u16()?,
                pad: r.u16()?,
            })
        })?;
        let frames = span(b, off[0], off[1], 8, "dsar frames", |r| {
            Ok(SpriteFrame {
                cell: r.u16()?,
                duration: r.u16()?,
                transform: r.u16()?,
                unknown: r.u16()?,
            })
        })?;
        let transforms = span(b, off[1], off[2], 16, "dsar transforms", |r| {
            Ok(Transform {
                dx: r.u16()? as i16,
                dy: r.u16()? as i16,
                sx: r.u32()? as i32,
                sy: r.u32()? as i32,
                rotation: r.u16()? as i16,
                pad: r.u16()?,
            })
        })?;
        let cells = span(b, off[2], off[3], 4, "dsar cells", |r| {
            Ok(Cell {
                first: r.u16()?,
                count: r.u8()?,
                pad: r.u8()?,
            })
        })?;
        let entries = span(b, off[3], off[4], 12, "dsar entries", |r| {
            Ok(Entry {
                x: r.u16()? as i16,
                y: r.u16()? as i16,
                character: r.u16()?,
                attr: r.u16()?,
                slot: r.u16()?,
                affine: r.u16()?,
            })
        })?;
        let affine = span(b, off[4], b.len(), 12, "dsar affine", |r| {
            Ok(Affine {
                sx: r.u32()? as i32,
                sy: r.u32()? as i32,
                rotation: r.u16()? as i16,
                pad: r.u16()?,
            })
        })?;
        for a in &animations {
            if a.frames > 0 && a.first_frame as usize + a.frames as usize > frames.len() {
                return Err(field("dsar animation frames", a.first_frame));
            }
        }
        for f in &frames {
            if f.transform != 0xFFFF && f.transform as usize >= transforms.len() {
                return Err(field("dsar frame transform", f.transform));
            }
        }
        for c in &cells {
            if c.count > 0 && c.first as usize + c.count as usize > entries.len() {
                return Err(field("dsar cell entries", c.first));
            }
        }
        Ok(Self {
            animations,
            frames,
            transforms,
            cells,
            entries,
            affine,
        })
    }

    fn write(&self, o: &mut Vec<u8>) {
        let mut at = 0x14u32;
        for n in [
            self.animations.len() * 8,
            self.frames.len() * 8,
            self.transforms.len() * 16,
            self.cells.len() * 4,
            self.entries.len() * 12,
        ] {
            at += n as u32;
            o.extend_from_slice(&at.to_le_bytes());
        }
        let p16 = |o: &mut Vec<u8>, v: u16| o.extend_from_slice(&v.to_le_bytes());
        let p32 = |o: &mut Vec<u8>, v: u32| o.extend_from_slice(&v.to_le_bytes());
        for a in &self.animations {
            [a.first_frame, a.attr, a.frames, a.pad]
                .iter()
                .for_each(|&v| p16(o, v));
        }
        for f in &self.frames {
            [f.cell, f.duration, f.transform, f.unknown]
                .iter()
                .for_each(|&v| p16(o, v));
        }
        for t in &self.transforms {
            p16(o, t.dx as u16);
            p16(o, t.dy as u16);
            p32(o, t.sx as u32);
            p32(o, t.sy as u32);
            p16(o, t.rotation as u16);
            p16(o, t.pad);
        }
        for c in &self.cells {
            p16(o, c.first);
            o.extend_from_slice(&[c.count, c.pad]);
        }
        for e in &self.entries {
            [
                e.x as u16,
                e.y as u16,
                e.character,
                e.attr,
                e.slot,
                e.affine,
            ]
            .iter()
            .for_each(|&v| p16(o, v));
        }
        for a in &self.affine {
            p32(o, a.sx as u32);
            p32(o, a.sy as u32);
            p16(o, a.rotation as u16);
            p16(o, a.pad);
        }
    }

    /// Frames naming a cell past the cell table (the program draws nothing for them).
    pub fn frames_past_cells(&self) -> usize {
        self.frames
            .iter()
            .filter(|f| f.cell != 0xFFFF && f.cell as usize >= self.cells.len())
            .count()
    }

    /// Draw cell `k` with `chars` and `pal` (a grey ramp without one). Returns the image
    /// and its origin, or `None` for an empty cell.
    pub fn render_cell(
        &self,
        k: usize,
        chars: &Characters,
        pal: Option<&[u16]>,
    ) -> Option<(Image, (i32, i32))> {
        const OBJ: [[(i32, i32); 4]; 3] = [
            [(8, 8), (16, 16), (32, 32), (64, 64)],
            [(16, 8), (32, 8), (32, 16), (64, 32)],
            [(8, 16), (8, 32), (16, 32), (32, 64)],
        ];
        let c = self.cells.get(k)?;
        let es = self
            .entries
            .get(c.first as usize..c.first as usize + c.count as usize)?;
        let boxes: Vec<(i32, i32, i32, i32)> = es
            .iter()
            .filter_map(|e| {
                let (w, h) = *OBJ
                    .get((e.attr & 3) as usize)?
                    .get((e.attr >> 2 & 3) as usize)?;
                Some((e.x as i32, e.y as i32, w, h))
            })
            .collect();
        if boxes.len() != es.len() || boxes.is_empty() {
            return None;
        }
        let x0 = boxes.iter().map(|b| b.0).min()?;
        let y0 = boxes.iter().map(|b| b.1).min()?;
        let x1 = boxes.iter().map(|b| b.0 + b.2).max()?;
        let y1 = boxes.iter().map(|b| b.1 + b.3).max()?;
        let mut img = canvas((x1 - x0) as usize, (y1 - y0) as usize);
        let grey = gray(256);
        let pal = pal.unwrap_or(&grey);
        // The first entry is drawn on top.
        for (e, &(x, y, w, h)) in es.iter().zip(&boxes).rev() {
            let bpp = if e.attr >> 8 & 1 == 1 { 8 } else { 4 };
            let (hf, vf, pn) = (
                e.attr >> 9 & 1 == 1,
                e.attr >> 10 & 1 == 1,
                (e.attr >> 4 & 15) as usize,
            );
            let base = e.character as usize * 32;
            let (w, h) = (w as usize, h as usize);
            for sy in 0..h {
                for sx in 0..w {
                    let v = if chars.mode & 2 != 0 {
                        // Row-major bitmap per sprite.
                        let i = sy * w + sx;
                        let b = chars.data.get(base + i * bpp / 8).copied();
                        b.map(|b| {
                            if bpp == 8 {
                                b
                            } else {
                                (b >> (4 * (i & 1))) & 15
                            }
                        })
                    } else {
                        let t = (sy / 8) * (w / 8) + sx / 8;
                        char_pixel(
                            &chars.data[base.min(chars.data.len())..],
                            t,
                            sx % 8,
                            sy % 8,
                            bpp,
                        )
                    };
                    let Some(v) = v.filter(|&v| v != 0) else {
                        continue;
                    };
                    let ci = v as usize + if bpp == 4 { pn * 16 } else { 0 };
                    let px = pal.get(ci).map_or([255, 0, 255, 255], |&c| bgr555(c, 255));
                    let dx = if hf { w - 1 - sx } else { sx };
                    let dy = if vf { h - 1 - sy } else { sy };
                    put(&mut img, (x - x0) as usize + dx, (y - y0) as usize + dy, px);
                }
            }
        }
        Some((img, (x0, y0)))
    }
}

impl PaletteAnimation {
    fn parse(b: &[u8]) -> Result<Self> {
        let mut r = Rd::new(b, "dsor");
        let n = r.u32()? as usize;
        let table = r.u32()?;
        let data = r.u32()? as usize;
        if table != 0xC || data != 0xC + 4 * n || data > b.len() {
            return Err(field("dsor header", table));
        }
        let rel: Vec<usize> = (0..n)
            .map(|_| r.u32().map(|v| v as usize))
            .collect::<Result<_>>()?;
        let mut tracks = Vec::with_capacity(n);
        for off in rel {
            if data + off != r.pos() {
                return Err(field("dsor record offset", off as u32));
            }
            let nk = r.u16()?;
            let color_bytes = r.u16()?;
            let first_color = r.u16()?;
            let stride = r.u16()? as usize;
            if color_bytes % 2 != 0 || stride != (4 + color_bytes as usize).div_ceil(4) * 4 {
                return Err(field("dsor stride", stride as u32));
            }
            let mut keys = Vec::with_capacity(nk as usize);
            for _ in 0..nk {
                let duration = r.u32()?;
                let colors = words(r.take(color_bytes as usize)?);
                if r.take(stride - 4 - color_bytes as usize)?
                    .iter()
                    .any(|&b| b != 0)
                {
                    return Err(field("dsor key padding", 0u32));
                }
                keys.push(PaletteKey { duration, colors });
            }
            tracks.push(PaletteTrack {
                first_color,
                color_bytes,
                keys,
            });
        }
        r.end()?;
        Ok(Self { tracks })
    }

    fn write(&self, o: &mut Vec<u8>) {
        let n = self.tracks.len() as u32;
        for v in [n, 0xC, 0xC + 4 * n] {
            o.extend_from_slice(&v.to_le_bytes());
        }
        let mut data = Vec::new();
        for t in &self.tracks {
            o.extend_from_slice(&(data.len() as u32).to_le_bytes());
            let stride = (4 + t.color_bytes as usize).div_ceil(4) * 4;
            for v in [
                t.keys.len() as u16,
                t.color_bytes,
                t.first_color,
                stride as u16,
            ] {
                data.extend_from_slice(&v.to_le_bytes());
            }
            for k in &t.keys {
                data.extend_from_slice(&k.duration.to_le_bytes());
                k.colors
                    .iter()
                    .for_each(|c| data.extend_from_slice(&c.to_le_bytes()));
                data.resize(data.len() + stride - 4 - t.color_bytes as usize, 0);
            }
        }
        o.extend_from_slice(&data);
    }
}

impl Characters {
    pub fn bpp(&self) -> usize {
        if self.mode & 1 != 0 {
            8
        } else {
            4
        }
    }

    /// A sheet `sheet_w` characters wide (32 when zero), index 0 transparent; a bitmap
    /// mode body draws as rows of `sheet_w * 8` pixels.
    pub fn sheet(&self, pal: Option<&[u16]>) -> Image {
        let bpp = self.bpp();
        let grey = gray(if bpp == 4 { 16 } else { 256 });
        let pal = pal.unwrap_or(&grey);
        let color = |v: u8| -> [u8; 4] {
            if v == 0 {
                return [0, 0, 0, 0];
            }
            pal.get(v as usize)
                .map_or([255, 0, 255, 255], |&c| bgr555(c, 255))
        };
        let sw = if self.sheet_w == 0 {
            32
        } else {
            self.sheet_w as usize
        };
        if self.mode & 2 != 0 {
            let w = sw * 8;
            let n = self.data.len() * 8 / bpp;
            let h = n.div_ceil(w).max(1);
            let mut img = canvas(w, h);
            for i in 0..n {
                let b = self.data[i * bpp / 8];
                let v = if bpp == 8 {
                    b
                } else {
                    (b >> (4 * (i & 1))) & 15
                };
                put(&mut img, i % w, i / w, color(v));
            }
            return img;
        }
        let n = self.data.len() / (8 * bpp);
        let cols = sw.min(n.max(1));
        let rows = n.div_ceil(cols).max(1);
        let mut img = canvas(cols * 8, rows * 8);
        for t in 0..n {
            for y in 0..8 {
                for x in 0..8 {
                    let v = char_pixel(&self.data, t, x, y, bpp).unwrap_or(0);
                    put(&mut img, t % cols * 8 + x, t / cols * 8 + y, color(v));
                }
            }
        }
        img
    }
}

impl Screen {
    /// Compose with `chars` (8×8 tiles) and `pal`; returns the image and the count of
    /// entries naming missing characters.
    pub fn render(&self, chars: &Characters, pal: Option<&[u16]>) -> (Image, usize) {
        let bpp = chars.bpp();
        let grey = gray(256);
        let pal = pal.unwrap_or(&grey);
        let (w, h) = (self.width as usize, self.height as usize);
        let n_chars = chars.data.len() / (8 * bpp);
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
                    let v = char_pixel(&chars.data, t, sx, sy, bpp).unwrap_or(0) as usize;
                    if v == 0 {
                        continue;
                    }
                    let ci = v + if bpp == 4 { p * 16 } else { 0 };
                    let px = pal.get(ci).map_or([255, 0, 255, 255], |&c| bgr555(c, 255));
                    put(&mut img, i % w * 8 + x, i / w * 8 + y, px);
                }
            }
        }
        (img, missing)
    }
}

/// The converter's stem: the name up to the last role token (`_bg_`, `_col_`, `_img_`,
/// `_ton_`, `_anime`), which the files of one picture share.
pub fn stem(name: &str) -> Option<&str> {
    let base = name.rsplit_once('.').map_or(name, |(b, _)| b);
    ["_bg_", "_col_", "_img_", "_ton_", "_anime"]
        .iter()
        .filter_map(|r| base.rfind(r).filter(|&i| i > 0))
        .max()
        .map(|i| &base[..i])
}
