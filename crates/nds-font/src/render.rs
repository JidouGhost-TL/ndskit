//! Text to image, following the G2D character and string layout rules.
//!
//! Sources (G2D function reference): `NNS_G2dCharCanvasDrawChar` draws the glyph image
//! `left` pixels past the pen, `glyphWidth` columns wide, from the cell top, and returns
//! with the pen advanced by `charWidth` (`Font_Overview`); `NNS_G2dTextCanvasInit` puts
//! `hSpace` between the end of one character and the start of the next, and starts each
//! line `linefeed + vSpace` after the previous one; `NNS_G2dFontGetStringWidth` ends a
//! line at `'\n'` (0x0A); `NNS_G2dTextCanvasDrawText` aligns lines left, centre or right.
//! Pixel value 0 is transparent and value `v > 0` uses colour `cl + v - 1`.
//!
//! Vertical-writing fonts (`Font_Overview` "縦書き/縦持ち"): the pen moves down by the
//! stored `charWidth` (the character height), lines run right to left, and a character's
//! drawing origin is its top-right corner. Rotated fonts store every glyph turned
//! clockwise by the flag angle so that the text reads upright on a sideways-held system.
//! Our corpus shows how the cell is aligned in each case (90 and 270: a pure rotation
//! of the left-aligned upright cell; 180: rotated, then left-aligned again within the
//! glyph width); the renderer undoes the rotation per glyph and lays text out upright.
//! [`RenderOptions::as_stored`] turns the finished image back to the stored orientation.
#[allow(unused_imports)]
use crate::prelude::*;
use crate::encoding::str_to_codes;
use crate::{Font, GlyphBlock};
use formatkit_core::{Error, Image, Result};

/// Line alignment (`NNS_G2D_HORIZONTALALIGN_*`; along the column for vertical fonts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// Text rendering parameters.
#[derive(Debug, Clone)]
pub struct RenderOptions {
    /// Pixels between characters (`hSpace`).
    pub h_space: i32,
    /// Pixels between lines (`vSpace`).
    pub v_space: i32,
    pub align: Align,
    /// Colours for pixel values `1..=2^bpp-1`; `None` uses a white-to-black ramp.
    pub palette: Option<Vec<[u8; 4]>>,
    /// Background (value 0) colour.
    pub background: [u8; 4],
    /// Empty border around the text, in pixels.
    pub margin: u32,
    /// Integer upscale factor (1 = native).
    pub scale: u32,
    /// For rotated fonts, return the image turned the way the glyphs are stored (as it
    /// appears on the unrotated screen) instead of upright.
    pub as_stored: bool,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            h_space: 0,
            v_space: 0,
            align: Align::Left,
            palette: None,
            background: [255, 255, 255, 255],
            margin: 2,
            scale: 1,
            as_stored: false,
        }
    }
}

const MAX_CANVAS: i64 = 8192;

/// A glyph image in reading orientation and the offset of its ink box from the pen.
struct Cell {
    w: usize,
    h: usize,
    px: Vec<u8>,
    shift: i64,
}

fn reading_cell(g: &GlyphBlock, index: u16, glyph_width: u8) -> Option<Cell> {
    let px = g.glyph_pixels(index as usize)?;
    let (cw, ch) = (g.cell_width as usize, g.cell_height as usize);
    let at = |x: usize, y: usize| px[y * cw + x];
    Some(match g.rotation_degrees() {
        0 => {
            // Only the glyph-width columns are drawn.
            let gw = (glyph_width as usize).min(cw);
            let mut out = vec![0u8; gw * ch];
            for y in 0..ch {
                out[y * gw..][..gw].copy_from_slice(&px[y * cw..][..gw]);
            }
            Cell {
                w: gw,
                h: ch,
                px: out,
                shift: 0,
            }
        }
        180 => {
            let mut out = vec![0u8; cw * ch];
            for y in 0..ch {
                for x in 0..cw {
                    out[y * cw + x] = at(cw - 1 - x, ch - 1 - y);
                }
            }
            let gw = (glyph_width as usize).min(cw);
            Cell {
                w: cw,
                h: ch,
                px: out,
                shift: -((cw - gw) as i64),
            }
        }
        rot => {
            // Reading cell is ch wide and cw tall.
            let (w, h) = (ch, cw);
            let mut out = vec![0u8; w * h];
            for y in 0..h {
                for x in 0..w {
                    out[y * w + x] = if rot == 90 {
                        at(cw - 1 - y, x)
                    } else {
                        at(y, ch - 1 - x)
                    };
                }
            }
            Cell {
                w,
                h,
                px: out,
                shift: 0,
            }
        }
    })
}

/// Render text given as a Rust string (converted with the font's encoding).
pub fn render_text(font: &Font, text: &str, opts: &RenderOptions) -> Result<Image> {
    let codes = str_to_codes(font.encoding(), text)?;
    render_codes(font, &codes, opts)
}

struct Draw {
    /// Position along the line (advance axis) and line number.
    along: i64,
    line: usize,
    cell: Cell,
}

/// Render a sequence of character codes; `0x0A` starts a new line.
pub fn render_codes(font: &Font, codes: &[u16], opts: &RenderOptions) -> Result<Image> {
    let g = font.glyphs();
    let vertical = g.is_vertical();
    if vertical && g.rotation_degrees() != 0 {
        return Err(Error::Unsupported(
            "rendering a rotated vertical-writing font".into(),
        ));
    }
    let step = font.info().linefeed as i64 + opts.v_space as i64;
    // Lay out along the advance axis per line.
    let mut draws = Vec::new();
    let mut lengths = vec![0i64];
    let mut pen = 0i64;
    let mut first = true;
    for &c in codes {
        if c == 0x0A {
            lengths.push(0);
            pen = 0;
            first = true;
            continue;
        }
        let idx = font.glyph_index(c);
        let w = font.widths_of(idx);
        if !first {
            pen += opts.h_space as i64;
        }
        first = false;
        if let Some(cell) = reading_cell(g, idx, w.glyph_width) {
            draws.push(Draw {
                along: pen + w.left as i64 + cell.shift,
                line: lengths.len() - 1,
                cell,
            });
        }
        pen += w.char_width as i64;
        *lengths.last_mut().expect("one line") = pen;
    }
    let longest = lengths.iter().copied().max().unwrap_or(0);
    let nlines = lengths.len() as i64;
    // Map (along, line) to image coordinates.
    let place = |d: &Draw| -> (i64, i64) {
        let len = lengths[d.line];
        let shift = match opts.align {
            Align::Left => 0,
            Align::Center => (longest - len) / 2,
            Align::Right => longest - len,
        };
        let along = d.along + shift;
        if vertical {
            // Columns right to left; origin is the cell's top-right corner.
            let right = (nlines - d.line as i64) * step;
            (right - d.cell.w as i64, along)
        } else {
            (along, d.line as i64 * step)
        }
    };
    let cell_extent = if g.rotation_degrees() % 180 == 90 {
        g.cell_width
    } else {
        g.cell_height
    } as i64;
    let (mut x0, mut y0, mut x1, mut y1) = if vertical {
        (0, 0, nlines * step, longest)
    } else {
        (0, 0, longest, (nlines - 1) * step + cell_extent)
    };
    for d in &draws {
        let (x, y) = place(d);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x + d.cell.w as i64);
        y1 = y1.max(y + d.cell.h as i64);
    }
    let m = opts.margin as i64;
    let (w, h) = ((x1 - x0).max(1) + 2 * m, (y1 - y0).max(1) + 2 * m);
    if w > MAX_CANVAS || h > MAX_CANVAS {
        return Err(Error::ResourceLimit {
            resource: "render canvas",
            requested: w.max(h) as u64,
            limit: MAX_CANVAS as u64,
        });
    }
    let (w, h) = (w as usize, h as usize);
    let mut values = vec![0u8; w * h];
    for d in &draws {
        let (x, y) = place(d);
        let (ox, oy) = ((x - x0 + m) as usize, (y - y0 + m) as usize);
        for yy in 0..d.cell.h {
            for xx in 0..d.cell.w {
                let v = d.cell.px[yy * d.cell.w + xx];
                if v != 0 {
                    values[(oy + yy) * w + ox + xx] = v;
                }
            }
        }
    }
    let (values, w, h) = if opts.as_stored {
        rotate_cw(values, w, h, g.rotation_degrees())
    } else {
        (values, w, h)
    };
    colorize(&values, w, h, g.bpp, opts)
}

/// Rotate a value grid clockwise by 0/90/180/270 degrees.
fn rotate_cw(v: Vec<u8>, w: usize, h: usize, deg: u16) -> (Vec<u8>, usize, usize) {
    match deg {
        90 => {
            let mut o = vec![0u8; w * h];
            for y in 0..h {
                for x in 0..w {
                    o[x * h + (h - 1 - y)] = v[y * w + x];
                }
            }
            (o, h, w)
        }
        180 => (v.into_iter().rev().collect(), w, h),
        270 => {
            let mut o = vec![0u8; w * h];
            for y in 0..h {
                for x in 0..w {
                    o[(w - 1 - x) * h + y] = v[y * w + x];
                }
            }
            (o, h, w)
        }
        _ => (v, w, h),
    }
}

pub(crate) fn ink_ramp(bpp: u8) -> Vec<[u8; 4]> {
    let max = (1u32 << bpp.min(8)) - 1;
    (1..=max)
        .map(|v| {
            let c = (255 - 255 * v / max) as u8;
            [c, c, c, 255]
        })
        .collect()
}

fn colorize(values: &[u8], w: usize, h: usize, bpp: u8, opts: &RenderOptions) -> Result<Image> {
    let ramp = ink_ramp(bpp);
    let pal = opts.palette.as_ref().unwrap_or(&ramp);
    let s = opts.scale.clamp(1, 16) as usize;
    let (sw, sh) = (w * s, h * s);
    if sw as i64 > MAX_CANVAS * 4 || sh as i64 > MAX_CANVAS * 4 {
        return Err(Error::ResourceLimit {
            resource: "render canvas",
            requested: sw.max(sh) as u64,
            limit: (MAX_CANVAS * 4) as u64,
        });
    }
    let mut rgba = vec![0u8; sw * sh * 4];
    for y in 0..sh {
        for x in 0..sw {
            let v = values[(y / s) * w + x / s];
            let c = if v == 0 {
                opts.background
            } else {
                *pal.get(v as usize - 1).unwrap_or(&[0, 0, 0, 255])
            };
            rgba[(y * sw + x) * 4..][..4].copy_from_slice(&c);
        }
    }
    Ok(Image {
        width: sw as u32,
        height: sh as u32,
        rgba,
    })
}
