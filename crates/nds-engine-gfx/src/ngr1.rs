//! `NGR1` (`.ngr`): one engine's 8-bit character graphics with palette, optional screen
//! map and a frame table.
//!
//! Typed from the engine's graphic loader in our decompiles. It appends `.ngr` to the
//! asset name, loads the file and (the magic is never compared) reads:
//!
//! - characters at `file + u32 @ +0x04`, `u32 @ +0x08` bytes;
//! - when `u32 @ +0x10` is not 0, a screen map at `file + u32 @ +0x0C`; the canvas size
//!   is then taken in 8-pixel units;
//! - the palette, copied from `file + u32 @ +0x14`, `u32 @ +0x18` bytes, into a 0x200-byte
//!   (256-color) buffer;
//! - the canvas size `u16 @ +0x24` × `u16 @ +0x26`, and one flag: `u8 @ +0x38 == 2`;
//! - when `u32 @ +0x20` is not 0, a frame table at `file + u32 @ +0x1C` of
//!   `u32 @ +0x20 / 12` 12-byte records.
//!
//! The fields chain (`+0x0C = +0x04 + +0x08`, `+0x14 = +0x0C + +0x10`) and the file ends
//! with the frame table, as checked on every corpus file:
//!
//! ```text
//! 0x00 'NGR1'  u32 chars_offset(0x40)  u32 chars_size  u32 map_offset
//! 0x10 u32 map_size  u32 pal_offset  u32 pal_size  u32 frames_offset
//! 0x20 u32 frames_size  u16 width  u16 height  0x28..0x40 (mode at 0x38; the rest not read)
//! chars | map (u16 per 8x8 cell) | palette (BGR555) | gap | frame records
//! ```
//!
//! The gap between the palette and the frame table (0 to 7 bytes, usually zero) and the
//! header bytes the loader does not read are kept as stored, so the write is exact.
//! Pixels are rendered for mode 1 (screen map) and mode 2 (characters only, whole
//! canvases one after another), the two layouts confirmed on the corpus; the other
//! modes keep their pixels undecoded.

#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;

use crate::error::{field, Error, Result};
use crate::texel::{bgr555, put};

pub const MAGIC: &[u8; 4] = b"NGR1";
const HEADER: usize = 0x40;
/// The most pixels [`Ngr1::to_image`] renders.
const MAX_PIXELS: usize = 1 << 24;
const FRAME: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ngr1 {
    pub width: u16,
    pub height: u16,
    /// `0x28..0x40` as stored (`mode` is byte 0x10 of it).
    pub extra: Vec<u8>,
    /// 8x8 characters, one byte per pixel.
    pub chars: Vec<u8>,
    /// Screen map (u16 character index per cell), empty when there is none.
    pub map: Vec<u8>,
    /// BGR555 colors.
    pub palette: Vec<u8>,
    /// Bytes between the palette and the frame table.
    pub gap: Vec<u8>,
    /// 12-byte frame records.
    pub frames: Vec<u8>,
}

fn rd(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

impl Ngr1 {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= HEADER && d.starts_with(MAGIC)
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return Err(Error::BadMagic);
        }
        let f: Vec<usize> = (1..9).map(|k| rd(d, 4 * k) as usize).collect();
        let (co, cs, mo, ms, po, ps, fo, fs) = (f[0], f[1], f[2], f[3], f[4], f[5], f[6], f[7]);
        if co != HEADER {
            return Err(field("characters offset", co as u64));
        }
        if mo != co + cs || po != mo + ms {
            return Err(Error::Decode("NGR1: sections do not chain".into()));
        }
        if fo < po + ps || fo - (po + ps) >= 32 || fo.checked_add(fs) != Some(d.len()) {
            return Err(Error::Decode(
                "NGR1: frame table does not end the file".into(),
            ));
        }
        if ps > 0x200 || ps % 2 != 0 || fs % FRAME != 0 {
            return Err(field("palette or frame table size", (ps | fs) as u64));
        }
        let width = u16::from_le_bytes([d[0x24], d[0x25]]);
        let height = u16::from_le_bytes([d[0x26], d[0x27]]);
        Ok(Self {
            width,
            height,
            extra: d[0x28..HEADER].to_vec(),
            chars: d[co..co + cs].to_vec(),
            map: d[mo..mo + ms].to_vec(),
            palette: d[po..po + ps].to_vec(),
            gap: d[po + ps..fo].to_vec(),
            frames: d[fo..].to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let co = HEADER;
        let mo = co + self.chars.len();
        let po = mo + self.map.len();
        let fo = po + self.palette.len() + self.gap.len();
        let mut o = Vec::with_capacity(fo + self.frames.len());
        o.extend_from_slice(MAGIC);
        for v in [
            co,
            self.chars.len(),
            mo,
            self.map.len(),
            po,
            self.palette.len(),
            fo,
            self.frames.len(),
        ] {
            o.extend_from_slice(&(v as u32).to_le_bytes());
        }
        o.extend_from_slice(&self.width.to_le_bytes());
        o.extend_from_slice(&self.height.to_le_bytes());
        o.extend_from_slice(&self.extra);
        for s in [
            &self.chars,
            &self.map,
            &self.palette,
            &self.gap,
            &self.frames,
        ] {
            o.extend_from_slice(s);
        }
        o
    }

    /// `u8 @ +0x38`.
    pub fn mode(&self) -> u8 {
        self.extra.get(0x10).copied().unwrap_or(0)
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len() / FRAME
    }

    pub fn colors(&self) -> usize {
        self.palette.len() / 2
    }

    fn color(&self, i: u8) -> [u8; 4] {
        let i = i as usize;
        if i == 0 || 2 * i + 2 > self.palette.len() {
            return [0; 4];
        }
        bgr555(
            u16::from_le_bytes([self.palette[2 * i], self.palette[2 * i + 1]]),
            255,
        )
    }

    /// The pixels as RGBA (color 0 transparent): mode 1 through the screen map, mode 2 as
    /// whole canvases stacked vertically. `None` for any other layout.
    pub fn to_image(&self) -> Option<Image> {
        let (w, h) = (self.width as usize, self.height as usize);
        if w == 0 || h == 0 || w % 8 != 0 || h % 8 != 0 || w * h > MAX_PIXELS {
            return None;
        }
        let cols = w / 8;
        let tile = |t: usize, x: usize, y: usize| self.chars.get(t * 64 + y * 8 + x).copied();
        match (self.mode(), self.map.is_empty()) {
            (1, false) => {
                if self.map.len() != cols * (h / 8) * 2 {
                    return None;
                }
                let mut img = crate::texel::canvas(w, h);
                for cy in 0..h / 8 {
                    for cx in 0..cols {
                        let m = 2 * (cy * cols + cx);
                        let t = u16::from_le_bytes([self.map[m], self.map[m + 1]]) as usize;
                        for y in 0..8 {
                            for x in 0..8 {
                                let p = tile(t, x, y)?;
                                put(&mut img, cx * 8 + x, cy * 8 + y, self.color(p));
                            }
                        }
                    }
                }
                Some(img)
            }
            (2, true) => {
                let n = self.chars.len() / (w * h);
                if n == 0 || !self.chars.len().is_multiple_of(w * h) || n * w * h > MAX_PIXELS {
                    return None;
                }
                let mut img = crate::texel::canvas(w, h * n);
                let per = cols * (h / 8);
                for k in 0..n * per {
                    let (f, c) = (k / per, k % per);
                    let (cx, cy) = (c % cols, c / cols);
                    for y in 0..8 {
                        for x in 0..8 {
                            let p = tile(k, x, y)?;
                            put(&mut img, cx * 8 + x, f * h + cy * 8 + y, self.color(p));
                        }
                    }
                }
                Some(img)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(mode: u8, map: bool) -> Ngr1 {
        let mut extra = vec![0u8; 0x18];
        extra[0x10] = mode;
        extra[0x11] = 0xFF;
        let chars: Vec<u8> = (0..128).map(|i| (i % 3) as u8).collect();
        Ngr1 {
            width: 8,
            height: if map { 8 } else { 16 },
            extra,
            chars,
            map: if map { vec![1, 0] } else { Vec::new() },
            palette: vec![0, 0, 0x1F, 0, 0xE0, 3],
            gap: vec![0, 0],
            frames: vec![0; 12],
        }
    }

    #[test]
    fn round_trips_and_renders() {
        for (mode, map) in [(1, true), (2, false)] {
            let n = sample(mode, map);
            let d = n.to_bytes();
            let p = Ngr1::parse(&d).unwrap();
            assert_eq!(p, n);
            assert_eq!(p.to_bytes(), d);
            let img = p.to_image().unwrap();
            assert_eq!((img.width, img.height), (8, if map { 8 } else { 16 }));
        }
    }

    #[test]
    fn rejects_malformed() {
        let d = sample(2, false).to_bytes();
        assert!(Ngr1::parse(&d[..d.len() - 1]).is_err());
        let mut bad = d.clone();
        bad[0xC] ^= 4;
        assert!(Ngr1::parse(&bad).is_err());
        assert!(Ngr1::parse(b"NGR1").is_err());
    }
}
