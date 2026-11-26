//! GIF87a / GIF89a, from the published GIF specification.
//!
//! [`Gif::parse`] keeps every byte that structures the stream: the logical screen
//! descriptor, the color tables, each extension and image with its data sub-blocks
//! exactly as chunked, and any bytes after the trailer. [`Gif::to_bytes`] therefore
//! reproduces the input. [`Gif::frames`] runs the LZW decoder and composes each image
//! onto the logical screen with the graphic-control disposal rules.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;

use crate::error::{field, Error, Result};
use crate::rd::Rd;

/// A run of data sub-blocks (`len, bytes…`, ended by a zero-length block), kept as chunked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubBlocks(pub Vec<Vec<u8>>);

impl SubBlocks {
    fn parse(r: &mut Rd) -> Result<Self> {
        let mut v = Vec::new();
        loop {
            let n = r.u8()? as usize;
            if n == 0 {
                return Ok(Self(v));
            }
            v.push(r.take(n)?.to_vec());
        }
    }

    fn write(&self, o: &mut Vec<u8>) {
        for b in &self.0 {
            o.push(b.len() as u8);
            o.extend_from_slice(b);
        }
        o.push(0);
    }

    /// The concatenated payload.
    pub fn joined(&self) -> Vec<u8> {
        self.0.concat()
    }
}

/// An image descriptor with its local color table and LZW data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GifImage {
    pub left: u16,
    pub top: u16,
    pub width: u16,
    pub height: u16,
    /// Packed field: local table flag, interlace, sort, table size.
    pub flags: u8,
    pub local_colors: Option<Vec<[u8; 3]>>,
    pub min_code_size: u8,
    pub data: SubBlocks,
}

impl GifImage {
    pub fn interlaced(&self) -> bool {
        self.flags & 0x40 != 0
    }
}

/// One block between the screen descriptor and the trailer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GifBlock {
    /// `0x21 label sub-blocks…` (0xF9 graphic control, 0xFE comment, 0x01 plain text,
    /// 0xFF application).
    Extension {
        label: u8,
        data: SubBlocks,
    },
    Image(GifImage),
}

/// The graphic control extension fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphicControl {
    pub disposal: u8,
    pub transparent: Option<u8>,
    /// Hundredths of a second.
    pub delay: u16,
}

impl GraphicControl {
    fn from_block(d: &SubBlocks) -> Option<Self> {
        let b = d.0.first()?;
        if b.len() < 4 {
            return None;
        }
        Some(Self {
            disposal: (b[0] >> 2) & 7,
            transparent: (b[0] & 1 != 0).then_some(b[3]),
            delay: u16::from_le_bytes([b[1], b[2]]),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gif {
    /// `b"87a"` or `b"89a"`.
    pub version: [u8; 3],
    pub width: u16,
    pub height: u16,
    /// Packed field: global table flag, color resolution, sort, table size.
    pub flags: u8,
    pub background: u8,
    pub aspect: u8,
    pub global_colors: Option<Vec<[u8; 3]>>,
    pub blocks: Vec<GifBlock>,
    /// Bytes after the trailer (0x3B).
    pub trailing: Vec<u8>,
}

fn colors(r: &mut Rd, flags: u8) -> Result<Option<Vec<[u8; 3]>>> {
    if flags & 0x80 == 0 {
        return Ok(None);
    }
    let n = 2usize << (flags & 7);
    let b = r.take(n * 3)?;
    Ok(Some(
        b.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
    ))
}

fn put_colors(o: &mut Vec<u8>, c: &Option<Vec<[u8; 3]>>) {
    if let Some(c) = c {
        for x in c {
            o.extend_from_slice(x);
        }
    }
}

/// One composed frame.
pub struct Frame {
    pub image: Image,
    pub delay: u16,
}

impl Gif {
    pub fn is_gif(data: &[u8]) -> bool {
        data.len() >= 6 && (&data[..6] == b"GIF87a" || &data[..6] == b"GIF89a")
    }

    /// Strict parse: a known version, every block well-formed up to the trailer.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !Self::is_gif(data) {
            return Err(Error::BadMagic);
        }
        let mut r = Rd::at(data, 3, "GIF");
        let version: [u8; 3] = r.take(3)?.try_into().unwrap();
        let width = r.u16()?;
        let height = r.u16()?;
        let flags = r.u8()?;
        let background = r.u8()?;
        let aspect = r.u8()?;
        let global_colors = colors(&mut r, flags)?;
        let mut blocks = Vec::new();
        loop {
            match r.u8()? {
                0x3B => break,
                0x21 => {
                    let label = r.u8()?;
                    blocks.push(GifBlock::Extension {
                        label,
                        data: SubBlocks::parse(&mut r)?,
                    });
                }
                0x2C => {
                    let left = r.u16()?;
                    let top = r.u16()?;
                    let w = r.u16()?;
                    let h = r.u16()?;
                    let f = r.u8()?;
                    let local_colors = colors(&mut r, f)?;
                    let min_code_size = r.u8()?;
                    if !(1..=11).contains(&min_code_size) {
                        return Err(field("LZW minimum code size", min_code_size));
                    }
                    blocks.push(GifBlock::Image(GifImage {
                        left,
                        top,
                        width: w,
                        height: h,
                        flags: f,
                        local_colors,
                        min_code_size,
                        data: SubBlocks::parse(&mut r)?,
                    }));
                }
                b => return Err(field("block introducer", b)),
            }
        }
        Ok(Self {
            version,
            width,
            height,
            flags,
            background,
            aspect,
            global_colors,
            blocks,
            trailing: r.rest().to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = b"GIF".to_vec();
        o.extend_from_slice(&self.version);
        o.extend_from_slice(&self.width.to_le_bytes());
        o.extend_from_slice(&self.height.to_le_bytes());
        o.extend_from_slice(&[self.flags, self.background, self.aspect]);
        put_colors(&mut o, &self.global_colors);
        for b in &self.blocks {
            match b {
                GifBlock::Extension { label, data } => {
                    o.extend_from_slice(&[0x21, *label]);
                    data.write(&mut o);
                }
                GifBlock::Image(im) => {
                    o.push(0x2C);
                    for v in [im.left, im.top, im.width, im.height] {
                        o.extend_from_slice(&v.to_le_bytes());
                    }
                    o.push(im.flags);
                    put_colors(&mut o, &im.local_colors);
                    o.push(im.min_code_size);
                    im.data.write(&mut o);
                }
            }
        }
        o.push(0x3B);
        o.extend_from_slice(&self.trailing);
        o
    }

    pub fn images(&self) -> impl Iterator<Item = &GifImage> {
        self.blocks.iter().filter_map(|b| match b {
            GifBlock::Image(i) => Some(i),
            _ => None,
        })
    }

    /// Extension labels in stream order.
    pub fn extension_labels(&self) -> Vec<u8> {
        self.blocks
            .iter()
            .filter_map(|b| match b {
                GifBlock::Extension { label, .. } => Some(*label),
                _ => None,
            })
            .collect()
    }

    /// Decode every image and compose it on the logical screen. A frame's canvas starts
    /// transparent; disposal 2 restores the frame's area to transparent and 3 to the
    /// canvas before the frame.
    pub fn frames(&self) -> Result<Vec<Frame>> {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut canvas = vec![0u8; w * h * 4];
        let mut out = Vec::new();
        let mut gce: Option<GraphicControl> = None;
        for b in &self.blocks {
            match b {
                GifBlock::Extension { label: 0xF9, data } => gce = GraphicControl::from_block(data),
                GifBlock::Extension { .. } => {}
                GifBlock::Image(im) => {
                    let pal = im
                        .local_colors
                        .as_ref()
                        .or(self.global_colors.as_ref())
                        .ok_or_else(|| Error::Decode("image without a color table".into()))?;
                    let idx = lzw_decode(
                        im.min_code_size,
                        &im.data.joined(),
                        im.width as usize * im.height as usize,
                    )?;
                    let rows = row_order(im.height as usize, im.interlaced());
                    let g = gce.take();
                    let before = (g.map(|g| g.disposal) == Some(3)).then(|| canvas.clone());
                    let trans = g.and_then(|g| g.transparent);
                    for (sy, &dy) in rows.iter().enumerate() {
                        let y = im.top as usize + dy;
                        if y >= h {
                            continue;
                        }
                        for sx in 0..im.width as usize {
                            let x = im.left as usize + sx;
                            if x >= w {
                                continue;
                            }
                            let Some(&ci) = idx.get(sy * im.width as usize + sx) else {
                                continue;
                            };
                            if Some(ci) == trans {
                                continue;
                            }
                            let c = pal.get(ci as usize).copied().unwrap_or([0, 0, 0]);
                            let p = (y * w + x) * 4;
                            canvas[p..p + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
                        }
                    }
                    out.push(Frame {
                        image: Image::new(self.width as u32, self.height as u32, canvas.clone()),
                        delay: g.map_or(0, |g| g.delay),
                    });
                    match g.map(|g| g.disposal) {
                        Some(2) => {
                            for y in im.top as usize..(im.top as usize + im.height as usize).min(h)
                            {
                                for x in
                                    im.left as usize..(im.left as usize + im.width as usize).min(w)
                                {
                                    let p = (y * w + x) * 4;
                                    canvas[p..p + 4].fill(0);
                                }
                            }
                        }
                        Some(3) => canvas = before.unwrap_or(canvas),
                        _ => {}
                    }
                }
            }
        }
        Ok(out)
    }
}

/// Source row `i` lands on display row `order[i]`.
fn row_order(h: usize, interlaced: bool) -> Vec<usize> {
    if !interlaced {
        return (0..h).collect();
    }
    let mut v = Vec::with_capacity(h);
    for (start, step) in [(0, 8), (4, 8), (2, 4), (1, 2)] {
        v.extend((start..h).step_by(step));
    }
    v
}

/// Variable-length LZW as the GIF specification defines it (LSB-first codes, clear and
/// end codes after the roots, at most 12-bit codes, a full table kept until a clear).
/// Returns up to `want` indices; a stream that stops short leaves the rest undecoded.
pub fn lzw_decode(min_code_size: u8, data: &[u8], want: usize) -> Result<Vec<u8>> {
    let mcs = min_code_size as u32;
    let clear = 1u32 << mcs;
    let eoi = clear + 1;
    // Table entry: (prefix code, last byte, length).
    let mut prefix = vec![0u16; 4096];
    let mut suffix = vec![0u8; 4096];
    let mut len = vec![0u16; 4096];
    for i in 0..clear {
        suffix[i as usize] = i as u8;
        len[i as usize] = 1;
    }
    let mut next = eoi + 1;
    let mut size = mcs + 1;
    let mut prev: Option<u32> = None;
    let mut out: Vec<u8> = Vec::with_capacity(want);
    let (mut acc, mut nbits, mut pos) = (0u32, 0u32, 0usize);
    let mut tmp = Vec::new();
    while out.len() < want {
        while nbits < size {
            let Some(&b) = data.get(pos) else {
                return Ok(out);
            };
            acc |= (b as u32) << nbits;
            nbits += 8;
            pos += 1;
        }
        let code = acc & ((1 << size) - 1);
        acc >>= size;
        nbits -= size;
        if code == clear {
            next = eoi + 1;
            size = mcs + 1;
            prev = None;
            continue;
        }
        if code == eoi {
            break;
        }
        let emit_code = if code < next {
            code
        } else if code == next && prev.is_some() {
            prev.unwrap()
        } else {
            return Err(Error::Decode(format!(
                "LZW code {code} beyond table {next}"
            )));
        };
        // Expand emit_code.
        tmp.clear();
        let mut c = emit_code;
        loop {
            tmp.push(suffix[c as usize]);
            if len[c as usize] <= 1 {
                break;
            }
            c = prefix[c as usize] as u32;
        }
        tmp.reverse();
        if code == next {
            tmp.push(tmp[0]);
        }
        if let Some(p) = prev {
            if next < 4096 {
                prefix[next as usize] = p as u16;
                // Either way the new entry ends with the first byte of this string.
                suffix[next as usize] = tmp[0];
                len[next as usize] = len[p as usize] + 1;
                next += 1;
                if next == (1 << size) && size < 12 {
                    size += 1;
                }
            }
        }
        out.extend_from_slice(&tmp);
        prev = Some(code);
    }
    out.truncate(want);
    Ok(out)
}
