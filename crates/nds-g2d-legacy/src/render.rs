//! PNG-ready renders of NITRO-CHARACTER files and the corpus-derived NTBG/NTPL blocks.
//! Pixel decoding, palette lookup and blitting are `nds-g2d`'s.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;
use nds_g2d::{
    blit_char, render::MAX_RENDER_BYTES, render_char, Bpp, G2dError, PaletteOptions, Rendered,
    Result,
};

use crate::framed::{BgData, ObjData};
use crate::nc::{BitMode, CellObj, NcFile, NcKind};

/// A gray ramp used when a set has no palette (16 or 256 steps).
pub fn gray_ramp(bpp: Bpp) -> Vec<u16> {
    let n = match bpp {
        Bpp::Four => 16,
        Bpp::Eight => 256,
    };
    (0..n)
        .map(|i| {
            let v = (i * 31 / (n - 1)) as u16;
            v | (v << 5) | (v << 10)
        })
        .collect()
}

fn new_image(w: usize, h: usize) -> Result<Image> {
    let bytes = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .filter(|&b| b > 0 && b <= MAX_RENDER_BYTES)
        .ok_or_else(|| G2dError::Render(format!("image {w}x{h} is empty or too large")))?;
    Ok(Image {
        width: w as u32,
        height: h as u32,
        rgba: vec![0; bytes],
    })
}

/// Unpack one 8×8 character (4bpp low nibble first, or 8bpp) from `data` at `index`.
fn char_at(data: &[u8], index: usize, bpp: Bpp) -> Option<[u8; 64]> {
    let n = bpp.char_bytes();
    let src = data.get(index.checked_mul(n)?..index * n + n)?;
    Some(unpack(src, bpp))
}

fn unpack(src: &[u8], bpp: Bpp) -> [u8; 64] {
    let mut out = [0u8; 64];
    match bpp {
        Bpp::Four => {
            for (i, &b) in src.iter().take(32).enumerate() {
                out[i * 2] = b & 15;
                out[i * 2 + 1] = b >> 4;
            }
        }
        Bpp::Eight => out.copy_from_slice(&src[..64]),
    }
    out
}

/// The ncg character sheet as the editor shows it: each character drawn with the
/// palette its `ATTR` entry names (4bpp and extended 8bpp), `palette` otherwise.
pub fn render_ncg(ncg: &NcFile, colors: &[u16], opts: PaletteOptions) -> Result<Rendered> {
    let c = ncg.char_block().ok_or(G2dError::MissingBlock("CHAR"))?;
    let (w, h) = (c.width as usize, c.height as usize);
    let mut img = new_image(w * 8, h * 8)?;
    let attr = ncg.attr();
    let stride = c.bit_mode.palette_colors();
    let mut missing_colors = 0;
    for i in 0..w * h {
        let Some(ix) = char_at(&c.data, i, c.bit_mode.bpp()) else {
            continue;
        };
        let pal = match c.bit_mode {
            BitMode::Color256x1 => 0,
            _ => attr.and_then(|a| a.data.get(i)).copied().unwrap_or(0) as usize,
        };
        let (px, m) = render_char(&ix, colors, pal * stride, opts);
        missing_colors += m;
        blit_char(
            &mut img,
            (i % w * 8) as u32,
            (i / w * 8) as u32,
            &px,
            false,
            false,
        );
    }
    Ok(Rendered {
        image: img,
        missing_chars: 0,
        missing_colors,
    })
}

/// Compose an nsc screen from its `SCRN` entries (row-major), the linked ncg's
/// characters and the ncl colors.
pub fn render_nsc(
    nsc: &NcFile,
    ncg: &NcFile,
    colors: &[u16],
    opts: PaletteOptions,
) -> Result<Rendered> {
    let s = nsc.screen().ok_or(G2dError::MissingBlock("SCRN"))?;
    let c = ncg.char_block().ok_or(G2dError::MissingBlock("CHAR"))?;
    let (w, h) = (s.width as usize, s.height as usize);
    let mut img = new_image(w * 8, h * 8)?;
    let bpp = if s.is_affine() {
        Bpp::Eight
    } else {
        s.bit_mode.bpp()
    };
    let count = c.data.len() / bpp.char_bytes();
    let (mut missing_chars, mut missing_colors) = (0, 0);
    for (i, e) in s.entries().into_iter().enumerate().take(w * h) {
        let name = e.char_name as usize;
        if name >= count {
            missing_chars += 1;
            continue;
        }
        let Some(ix) = char_at(&c.data, name, bpp) else {
            continue;
        };
        let base = match (s.eight_bit_names(), s.bit_mode) {
            (true, _) | (_, BitMode::Color256x1) => 0,
            (_, BitMode::Color16x16) => e.palette as usize * 16,
            (_, BitMode::Color256x16) => e.palette as usize * 256,
        };
        let (px, m) = render_char(&ix, colors, base, opts);
        missing_colors += m;
        blit_char(
            &mut img,
            (i % w * 8) as u32,
            (i / w * 8) as u32,
            &px,
            e.h_flip,
            e.v_flip,
        );
    }
    Ok(Rendered {
        image: img,
        missing_chars,
        missing_colors,
    })
}

/// Bounding box of a cell's OBJ in pixels: (min x, min y, width, height).
pub fn cell_bounds(objs: &[CellObj]) -> Option<(i32, i32, u32, u32)> {
    let mut b: Option<(i32, i32, i32, i32)> = None;
    for o in objs {
        let (w, h) = o.dimensions()?;
        let (x0, y0) = (o.x as i32, o.y as i32);
        let (x1, y1) = (x0 + w as i32, y0 + h as i32);
        b = Some(match b {
            None => (x0, y0, x1, y1),
            Some((a, c, d, e)) => (a.min(x0), c.min(y0), d.max(x1), e.max(y1)),
        });
    }
    b.map(|(a, c, d, e)| (a, c, (d - a) as u32, (e - c) as u32))
}

/// Render cell `index` of an nce file. 2D-mapped cells take characters from the linked
/// ncg sheet (`OAMCharName` is the sheet position of the OBJ's top-left character);
/// 1D-mapped cells take them from the nce `CHAR` block, `OAMCharName` counting in units
/// of the mapping boundary (32 bytes for 1D 32K … 256 for 1D 256K — *inferred*: it is
/// the only unit for which every corpus OBJ stays inside its cell's characters).
/// Later OBJ are drawn first (OAM priority order).
pub fn render_cell(
    nce: &NcFile,
    index: usize,
    ncg: Option<&NcFile>,
    colors: &[u16],
    opts: PaletteOptions,
) -> Result<Rendered> {
    if nce.kind != NcKind::Cell {
        return Err(G2dError::Render("not an nce file".into()));
    }
    let cells = nce.cells().ok_or(G2dError::MissingBlock("CELL"))?;
    let objs = cells
        .cells
        .get(index)
        .ok_or_else(|| G2dError::Render(format!("no cell {index}")))?;
    let mode = nce.mode().ok_or(G2dError::MissingBlock("MODE"))?;
    let (x0, y0, w, h) = cell_bounds(objs).unwrap_or((0, 0, 8, 8));
    let mut img = new_image(w.max(8) as usize, h.max(8) as usize)?;
    let (mut missing_chars, mut missing_colors) = (0, 0);
    let sheet = ncg.and_then(NcFile::char_block);
    let one_d = nce.char_1d();
    let cell_chars: Option<&[u8]> = if mode.mapping.is_1d() {
        one_d.and_then(|c| {
            let i = if mode.compression == 1 { 0 } else { index };
            c.cells.get(i).map(Vec::as_slice)
        })
    } else {
        None
    };
    for o in objs.iter().rev() {
        let Some((ow, oh)) = o.dimensions() else {
            continue;
        };
        let bpp = if o.color_mode != 0 {
            Bpp::Eight
        } else {
            Bpp::Four
        };
        let (tw, th) = (ow as usize / 8, oh as usize / 8);
        let base = if bpp == Bpp::Four {
            o.color_param as usize * 16
        } else {
            0
        };
        for ty in 0..th {
            for tx in 0..tw {
                let ix = if mode.mapping.is_1d() {
                    let unit = 32usize << (mode.mapping.to_u32() - 1);
                    let off = o.char_name as usize * unit + (ty * tw + tx) * bpp.char_bytes();
                    cell_chars
                        .and_then(|d| d.get(off..off + bpp.char_bytes()))
                        .map(|s| unpack(s, bpp))
                } else {
                    sheet.and_then(|s| {
                        let sw = s.width as usize;
                        let n = o.char_name as usize;
                        let (cx, cy) = (n % sw.max(1) + tx, n / sw.max(1) + ty);
                        if cx >= sw {
                            return None;
                        }
                        char_at(&s.data, cy * sw + cx, s.bit_mode.bpp())
                    })
                };
                let Some(ix) = ix else {
                    missing_chars += 1;
                    continue;
                };
                let (px, m) = render_char(&ix, colors, base, opts);
                missing_colors += m;
                let (hf, vf) = (o.h_flip != 0, o.v_flip != 0);
                let dx = if hf { tw - 1 - tx } else { tx };
                let dy = if vf { th - 1 - ty } else { ty };
                let x = o.x as i32 - x0 + (dx * 8) as i32;
                let y = o.y as i32 - y0 + (dy * 8) as i32;
                if x >= 0 && y >= 0 {
                    blit_char(&mut img, x as u32, y as u32, &px, hf, vf);
                }
            }
        }
    }
    Ok(Rendered {
        image: img,
        missing_chars,
        missing_colors,
    })
}

/// Compose an `NTBG` `BGDT` screen (a mode 0x10 bitmap draws its indices directly).
pub fn render_bgdt(bg: &BgData, colors: &[u16], opts: PaletteOptions) -> Result<Rendered> {
    let (w, h) = (bg.width as usize, bg.height as usize);
    let mut img = new_image(w * 8, h * 8)?;
    let (mut missing_chars, mut missing_colors) = (0, 0);
    if bg.is_bitmap() {
        for (i, &ix) in bg.chars.iter().enumerate().take(w * h * 64) {
            if ix == 0 && opts.transparent_zero {
                continue;
            }
            match colors.get(ix as usize) {
                Some(&c) => img.rgba[i * 4..i * 4 + 4].copy_from_slice(
                    &formatkit_pixel::bgr555_to_rgba(c, formatkit_pixel::Alpha555Policy::Opaque),
                ),
                None => missing_colors += 1,
            }
        }
        return Ok(Rendered {
            image: img,
            missing_chars,
            missing_colors,
        });
    }
    let bpp = bg.bpp();
    let count = bg.chars.len() / bpp.char_bytes();
    let extended = bg.bpp_code == 2 && colors.len() > 256;
    for (i, (name, hf, vf, pal)) in bg.entries().into_iter().enumerate().take(w * h) {
        let name = name as usize;
        if name >= count {
            missing_chars += 1;
            continue;
        }
        let Some(ix) = char_at(&bg.chars, name, bpp) else {
            continue;
        };
        let base = match bg.bpp_code {
            0 => pal as usize * 16,
            2 if extended => pal as usize * 256,
            _ => 0,
        };
        let (px, m) = render_char(&ix, colors, base, opts);
        missing_colors += m;
        blit_char(
            &mut img,
            (i % w * 8) as u32,
            (i / w * 8) as u32,
            &px,
            hf,
            vf,
        );
    }
    Ok(Rendered {
        image: img,
        missing_chars,
        missing_colors,
    })
}

/// Compose an `NTBG` `OBJD` cell grid: `cols × rows` cells of the block's OBJ size, each
/// cell's characters in 1D order from its first character (32-byte units).
pub fn render_objd(ob: &ObjData, colors: &[u16], opts: PaletteOptions) -> Result<Rendered> {
    let (cw, ch) = ob.cell_size();
    let (cw, ch) = (cw as usize, ch as usize);
    let cols = ob.cols as usize;
    let mut img = new_image(cols * cw, ob.rows as usize * ch)?;
    let (mut missing_chars, mut missing_colors) = (0, 0);
    for (k, &cell) in ob.cells.iter().enumerate() {
        let (ox, oy) = (k % cols * cw, k / cols * ch);
        let first = (cell & 0xFFFF) as usize * 32;
        if ob.format == 0x30 {
            let Some(px) = ob.chars.get(first..first + cw * ch * 2) else {
                missing_chars += 1;
                continue;
            };
            for (i, c) in px.chunks_exact(2).enumerate() {
                let v = u16::from_le_bytes([c[0], c[1]]);
                let a = if v & 0x8000 != 0 { 255 } else { 0 };
                let mut rgba =
                    formatkit_pixel::bgr555_to_rgba(v, formatkit_pixel::Alpha555Policy::Opaque);
                rgba[3] = a;
                let o = ((oy + i / cw) * img.width as usize + ox + i % cw) * 4;
                img.rgba[o..o + 4].copy_from_slice(&rgba);
            }
            continue;
        }
        let bpp = if ob.format == 0x20 {
            Bpp::Four
        } else {
            Bpp::Eight
        };
        let base = if ob.format == 0x20 {
            (cell >> 28) as usize * 16
        } else {
            0
        };
        let per_row = cw / 8;
        for t in 0..per_row * (ch / 8) {
            let off = first + t * bpp.char_bytes();
            let Some(src) = ob.chars.get(off..off + bpp.char_bytes()) else {
                missing_chars += 1;
                continue;
            };
            let (px, m) = render_char(&unpack(src, bpp), colors, base, opts);
            missing_colors += m;
            blit_char(
                &mut img,
                (ox + t % per_row * 8) as u32,
                (oy + t / per_row * 8) as u32,
                &px,
                false,
                false,
            );
        }
    }
    Ok(Rendered {
        image: img,
        missing_chars,
        missing_colors,
    })
}
