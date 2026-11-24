//! Rendering cells and animation frames to RGBA, using character and palette data from
//! `nds-g2d` (NCGR/NCBR, NCLR).
//!
//! Character addressing follows the OBJ rules of the NITRO Programming Manual: in 1D
//! mapping an OBJ's characters are consecutive from `charName × boundary` bytes; in 2D
//! mapping the character area is a sheet 32 characters (of 32 bytes) wide and an 8 bpp
//! character spans two names. A VRAM-transfer cell bank adds the cell's
//! `srcDataOffset`. Bitmap-layout (NCBR) data without a 2D size is read as one bitmap
//! per OBJ at its character address (the texture form g2dcvtr `-bmp` describes; an
//! inference checked against the corpus, not a documented rule). Characters are drawn last OBJ first, so OBJ 0 ends on top. Affine
//! OBJs are drawn unrotated (a double-size OBJ centred in its doubled box) and hidden
//! OBJs are skipped. Colour 0 is transparent.

use crate::anim::{AnimSequence, FrameContent};
use crate::cell::{Cell, CellBank, MappingMode};
use crate::oam::ObjEffect;
use formatkit_core::Image;
use nds_g2d::{CharacterData, PaletteData};

/// Largest rendered image (RGBA bytes).
pub const MAX_RENDER_BYTES: usize = 32 << 20;

/// Character and palette data a cell bank draws from.
pub struct Graphics<'a> {
    pub chars: &'a CharacterData,
    pub palette: &'a PaletteData,
}

/// A rendered cell or frame.
#[derive(Debug, Clone)]
pub struct Rendered {
    pub image: Image,
    /// Image pixel of the cell's origin (0, 0).
    pub origin: (i32, i32),
    /// Characters outside the character data (drawn transparent).
    pub missing_chars: usize,
    /// OBJs drawn.
    pub objs: usize,
}

/// Pixel extent `(min_x, min_y, max_x, max_y)` (max exclusive) of a cell's visible OBJs.
pub fn cell_extent(cell: &Cell) -> Option<(i32, i32, i32, i32)> {
    let mut ext: Option<(i32, i32, i32, i32)> = None;
    for o in &cell.oams {
        let Some((w, h)) = o.dimensions() else {
            continue;
        };
        let (w, h) = match o.effect() {
            ObjEffect::Hidden => continue,
            ObjEffect::Affine { double: true, .. } => (2 * w as i32, 2 * h as i32),
            _ => (w as i32, h as i32),
        };
        let (x, y) = (o.x() as i32, o.y() as i32);
        ext = Some(match ext {
            None => (x, y, x + w, y + h),
            Some((a, b, c, d)) => (a.min(x), b.min(y), c.max(x + w), d.max(y + h)),
        });
    }
    ext
}

fn new_image(w: i32, h: i32) -> Option<Image> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let bytes = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    (bytes <= MAX_RENDER_BYTES).then(|| Image {
        width: w as u32,
        height: h as u32,
        rgba: vec![0; bytes],
    })
}

fn color(c: u16) -> [u8; 4] {
    formatkit_pixel::bgr555_to_rgba(c, formatkit_pixel::Alpha555Policy::Opaque)
}

fn effective_mapping(bank: &CellBank, chars: &CharacterData) -> MappingMode {
    match bank.mapping {
        MappingMode::Undefined(_) => match chars.mapping.boundary_bytes() {
            Some(32) => MappingMode::OneD32,
            Some(64) => MappingMode::OneD64,
            Some(128) => MappingMode::OneD128,
            Some(256) => MappingMode::OneD256,
            _ => MappingMode::TwoD,
        },
        m => m,
    }
}

/// Draw cell `cell_index` onto `img` with the cell origin at image pixel `origin`.
/// Returns `(missing characters, OBJs drawn)`.
pub fn draw_cell(
    img: &mut Image,
    origin: (i32, i32),
    bank: &CellBank,
    cell_index: usize,
    gfx: &Graphics,
) -> (usize, usize) {
    let Some(cell) = bank.cells.get(cell_index) else {
        return (0, 0);
    };
    let chars = gfx.chars;
    let ncgr_bytes = chars.bpp().char_bytes();
    let bitmap_w = chars.size_in_chars().map(|(w, _)| w);
    let mapping = effective_mapping(bank, chars);
    let base = bank
        .vram_transfer
        .as_ref()
        .and_then(|v| v.cells.get(cell_index))
        .map_or(0, |t| t.src_offset as usize);
    let colors = &gfx.palette.colors;
    let bitmap_1d =
        chars.layout() == nds_g2d::CharacterLayout::Bitmap && chars.size_in_chars().is_none();
    let (mut missing, mut objs) = (0, 0);
    for o in cell.oams.iter().rev() {
        let Some((w, h)) = o.dimensions() else {
            continue;
        };
        let (mut ox, mut oy) = (o.x() as i32, o.y() as i32);
        let (fh, fv) = match o.effect() {
            ObjEffect::Hidden => continue,
            ObjEffect::Normal { flip_h, flip_v } => (flip_h, flip_v),
            ObjEffect::Affine { double, .. } => {
                if double {
                    ox += w as i32 / 2;
                    oy += h as i32 / 2;
                }
                (false, false)
            }
        };
        objs += 1;
        let eight = o.is_8bpp();
        let obj_bytes = if eight { 64 } else { 32 };
        let pal_base = if eight {
            if gfx.palette.is_extended() {
                o.palette() as usize * 256
            } else {
                0
            }
        } else {
            o.palette() as usize * 16
        };
        let (wt, ht) = (w as usize / 8, h as usize / 8);
        if bitmap_1d {
            // 1D bitmap-layout data (NCBR, `-bmp`): each OBJ's pixels are one
            // `w`×`h` bitmap of lines starting at its character address.
            let start = match mapping.boundary() {
                Some(b) => base + o.char_name() as usize * b,
                None => base + o.char_name() as usize * 32,
            };
            let bits = if chars.bpp() == nds_g2d::Bpp::Eight {
                8
            } else {
                4
            };
            for py in 0..h as usize {
                for px in 0..w as usize {
                    let n = py * w as usize + px;
                    let Some(&b) = chars.data.get(start + n * bits / 8) else {
                        missing += 1;
                        continue;
                    };
                    let v = if bits == 8 {
                        b
                    } else if n.is_multiple_of(2) {
                        b & 0xF
                    } else {
                        b >> 4
                    } as usize;
                    if v == 0 {
                        continue;
                    }
                    let dx = if fh { w as usize - 1 - px } else { px };
                    let dy = if fv { h as usize - 1 - py } else { py };
                    let (x, y) = (origin.0 + ox + dx as i32, origin.1 + oy + dy as i32);
                    if x < 0 || y < 0 || x >= img.width as i32 || y >= img.height as i32 {
                        continue;
                    }
                    let Some(&c) = colors.get(pal_base + v) else {
                        continue;
                    };
                    let at = (y as usize * img.width as usize + x as usize) * 4;
                    img.rgba[at..at + 4].copy_from_slice(&color(c));
                }
            }
            continue;
        }
        for ty in 0..ht {
            for tx in 0..wt {
                let byte = match mapping.boundary() {
                    Some(b) => base + o.char_name() as usize * b + (ty * wt + tx) * obj_bytes,
                    None => {
                        let step = if eight { 2 } else { 1 };
                        base + (o.char_name() as usize + ty * 32 + tx * step) * 32
                    }
                };
                let Some(ix) = chars.char_indices(byte / ncgr_bytes, bitmap_w) else {
                    missing += 1;
                    continue;
                };
                let dx = if fh { wt - 1 - tx } else { tx };
                let dy = if fv { ht - 1 - ty } else { ty };
                let px0 = origin.0 + ox + 8 * dx as i32;
                let py0 = origin.1 + oy + 8 * dy as i32;
                for py in 0..8 {
                    for px in 0..8 {
                        let sx = if fh { 7 - px } else { px };
                        let sy = if fv { 7 - py } else { py };
                        let v = ix[sy * 8 + sx] as usize;
                        if v == 0 {
                            continue;
                        }
                        let (x, y) = (px0 + px as i32, py0 + py as i32);
                        if x < 0 || y < 0 || x >= img.width as i32 || y >= img.height as i32 {
                            continue;
                        }
                        let Some(&c) = colors.get(pal_base + v) else {
                            continue;
                        };
                        let at = (y as usize * img.width as usize + x as usize) * 4;
                        img.rgba[at..at + 4].copy_from_slice(&color(c));
                    }
                }
            }
        }
    }
    (missing, objs)
}

/// Render one cell, cropped to its OBJs.
pub fn render_cell(bank: &CellBank, index: usize, gfx: &Graphics) -> Option<Rendered> {
    let (x0, y0, x1, y1) = cell_extent(bank.cells.get(index)?)?;
    let mut image = new_image(x1 - x0, y1 - y0)?;
    let origin = (-x0, -y0);
    let (missing_chars, objs) = draw_cell(&mut image, origin, bank, index, gfx);
    Some(Rendered {
        image,
        origin,
        missing_chars,
        objs,
    })
}

/// The 2×3 affine (`a b tx; c d ty`) of a frame's SRT, mapping cell space to frame space.
/// `rotZ` is taken as a 16-bit angle turning clockwise on screen (y down).
fn frame_affine(c: &FrameContent) -> [f64; 6] {
    match *c {
        FrameContent::Index(_) => [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        FrameContent::T { px, py, .. } => [1.0, 0.0, px as f64, 0.0, 1.0, py as f64],
        FrameContent::Srt(s) => {
            let sx = s.sx as f64 / 4096.0;
            let sy = s.sy as f64 / 4096.0;
            let t = s.rot_z as f64 * std::f64::consts::TAU / 65536.0;
            let (sn, cs) = t.sin_cos();
            [
                cs * sx,
                -sn * sy,
                s.px as f64,
                sn * sx,
                cs * sy,
                s.py as f64,
            ]
        }
    }
}

fn transformed_extent(e: (i32, i32, i32, i32), m: &[f64; 6]) -> (i32, i32, i32, i32) {
    let pts = [(e.0, e.1), (e.2, e.1), (e.0, e.3), (e.2, e.3)];
    let (mut a, mut b, mut c, mut d) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (x, y) in pts {
        let (x, y) = (x as f64, y as f64);
        let u = m[0] * x + m[1] * y + m[2];
        let v = m[3] * x + m[4] * y + m[5];
        a = a.min(u);
        b = b.min(v);
        c = c.max(u);
        d = d.max(v);
    }
    (
        a.floor() as i32,
        b.floor() as i32,
        c.ceil() as i32,
        d.ceil() as i32,
    )
}

/// Common frame-space extent of a cell animation sequence.
pub fn sequence_extent(bank: &CellBank, seq: &AnimSequence) -> Option<(i32, i32, i32, i32)> {
    let mut ext: Option<(i32, i32, i32, i32)> = None;
    for f in &seq.frames {
        let Some(cell) = bank.cells.get(f.content.index() as usize) else {
            continue;
        };
        let Some(e) = cell_extent(cell) else {
            continue;
        };
        let t = transformed_extent(e, &frame_affine(&f.content));
        ext = Some(match ext {
            None => t,
            Some(a) => (a.0.min(t.0), a.1.min(t.1), a.2.max(t.2), a.3.max(t.3)),
        });
    }
    ext
}

/// Render frame `frame` of a cell animation sequence on the canvas `extent` (from
/// [`sequence_extent`], so all frames of a sequence align). SRT frames are scaled and
/// rotated about the cell origin with nearest-neighbour sampling.
pub fn render_anim_frame(
    bank: &CellBank,
    seq: &AnimSequence,
    frame: usize,
    extent: (i32, i32, i32, i32),
    gfx: &Graphics,
) -> Option<Rendered> {
    let f = seq.frames.get(frame)?;
    let ci = f.content.index() as usize;
    let mut image = new_image(extent.2 - extent.0, extent.3 - extent.1)?;
    let origin = (-extent.0, -extent.1);
    let m = frame_affine(&f.content);
    if m[0] == 1.0 && m[1] == 0.0 && m[3] == 0.0 && m[4] == 1.0 {
        let o = (origin.0 + m[2] as i32, origin.1 + m[5] as i32);
        let (missing_chars, objs) = draw_cell(&mut image, o, bank, ci, gfx);
        return Some(Rendered {
            image,
            origin,
            missing_chars,
            objs,
        });
    }
    let Some(cell) = render_cell(bank, ci, gfx) else {
        return Some(Rendered {
            image,
            origin,
            missing_chars: 0,
            objs: 0,
        });
    };
    let det = m[0] * m[4] - m[1] * m[3];
    if det.abs() < 1e-9 {
        return Some(Rendered {
            image,
            origin,
            missing_chars: cell.missing_chars,
            objs: cell.objs,
        });
    }
    let inv = [m[4] / det, -m[1] / det, -m[3] / det, m[0] / det];
    let (cw, chh) = (cell.image.width as i32, cell.image.height as i32);
    for y in 0..image.height as i32 {
        for x in 0..image.width as i32 {
            let u = (x - origin.0) as f64 + 0.5 - m[2];
            let v = (y - origin.1) as f64 + 0.5 - m[5];
            let sx = (inv[0] * u + inv[1] * v).floor() as i32 + cell.origin.0;
            let sy = (inv[2] * u + inv[3] * v).floor() as i32 + cell.origin.1;
            if sx < 0 || sy < 0 || sx >= cw || sy >= chh {
                continue;
            }
            let s = (sy as usize * cw as usize + sx as usize) * 4;
            if cell.image.rgba[s + 3] == 0 {
                continue;
            }
            let d = (y as usize * image.width as usize + x as usize) * 4;
            let px: [u8; 4] = cell.image.rgba[s..s + 4].try_into().unwrap();
            image.rgba[d..d + 4].copy_from_slice(&px);
        }
    }
    Some(Rendered {
        image,
        origin,
        missing_chars: cell.missing_chars,
        objs: cell.objs,
    })
}

/// Encode an image as PNG.
pub fn to_png(image: &Image) -> Option<Vec<u8>> {
    formatkit_codec::png::encode_rgba_png(image, MAX_RENDER_BYTES * 2).ok()
}
