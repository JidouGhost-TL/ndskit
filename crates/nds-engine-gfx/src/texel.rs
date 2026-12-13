//! Shared pixel helpers: BGR555, GX texel formats over linear rows, 8×8 characters.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;

use crate::error::{field, Error, Result};

/// BGR555 to RGBA with 5-to-8-bit expansion.
pub fn bgr555(c: u16, alpha: u8) -> [u8; 4] {
    let mut px =
        formatkit_pixel::Pixel16Format::Bgr555(formatkit_pixel::Alpha555Policy::Opaque).decode(c);
    px[3] = alpha;
    px
}

/// Little-endian u16 words.
pub fn words(b: &[u8]) -> Vec<u16> {
    b.chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect()
}

/// A grey ramp of `n` BGR555 colors standing in for a missing palette.
pub fn gray(n: usize) -> Vec<u16> {
    (0..n)
        .map(|i| (i * 31 / (n - 1).max(1)) as u16 * 0x421)
        .collect()
}

/// GX texel formats (`TEXFMT` codes 1–4, 6, 7; the 4×4 compressed format is not used by
/// any file here).
pub fn gx_bits(fmt: u8) -> Option<usize> {
    Some(match fmt {
        1 | 4 | 6 => 8,
        2 => 2,
        3 => 4,
        7 => 16,
        _ => return None,
    })
}

pub fn gx_name(fmt: u8) -> &'static str {
    match fmt {
        0 => "none",
        1 => "a3i5",
        2 => "pltt4",
        3 => "pltt16",
        4 => "pltt256",
        5 => "comp4x4",
        6 => "a5i3",
        _ => "direct",
    }
}

/// Decode `w`×`h` texels of GX format `fmt` stored as linear rows of `stride` texels
/// (low bits first). Palette indices outside `pal` are drawn opaque magenta;
/// `color0_transparent` makes index 0 transparent in the 4/16/256-color formats.
/// Texels past the end of `tex` read as zero.
pub fn decode_gx(
    fmt: u8,
    w: usize,
    h: usize,
    stride: usize,
    tex: &[u8],
    pal: &[u16],
    color0_transparent: bool,
) -> Result<Image> {
    let bits = gx_bits(fmt).ok_or_else(|| Error::Decode(format!("texel format {fmt}")))?;
    let mut rgba = vec![0u8; w * h * 4];
    let col = |i: usize, a: u8| -> [u8; 4] {
        match pal.get(i) {
            Some(&c) => bgr555(c, a),
            None => [255, 0, 255, 255],
        }
    };
    for y in 0..h {
        for x in 0..w {
            let i = y * stride + x;
            let bit = i * bits;
            let byte = |o: usize| tex.get(o).copied().unwrap_or(0) as usize;
            let v = match bits {
                16 => byte(bit / 8) | byte(bit / 8 + 1) << 8,
                8 => byte(bit / 8),
                b => (byte(bit / 8) >> (bit % 8)) & ((1 << b) - 1),
            };
            let px = match fmt {
                1 => {
                    let a = (v >> 5) as u32;
                    col(v & 31, ((a * 4 + a / 2) * 255 / 31) as u8)
                }
                6 => col(v & 7, ((v >> 3) * 255 / 31) as u8),
                7 => bgr555(v as u16, if v & 0x8000 != 0 { 255 } else { 0 }),
                _ if v == 0 && color0_transparent => [0, 0, 0, 0],
                _ => col(v, 255),
            };
            let o = (y * w + x) * 4;
            rgba[o..o + 4].copy_from_slice(&px);
        }
    }
    Ok(Image::new(w as u32, h as u32, rgba))
}

/// 8×8 characters in row-major character order (`w / 8` per row) to linear rows of `w`
/// texels at `bits` per texel. When `h` is not a multiple of 8 the last row of
/// characters holds only the remaining lines of each character. Missing data reads as
/// zero.
///
/// This is the one untiler for every `bits` the GX texel formats use (2, 4, 8 or 16):
/// `formatkit_pixel::chunky::untile_chunky_8x8` only covers byte-aligned `bits` with `w`
/// and `h` both multiples of 8 and the full input present, so it cannot replace this for
/// the sub-byte (2/4-bit packed) or partial-last-row cases every GX file can carry
/// (recorded as a FormatKit want).
pub fn untile(chars: &[u8], w: usize, h: usize, bits: usize) -> Result<Vec<u8>> {
    let total_bytes = w
        .checked_mul(h)
        .and_then(|wh| wh.checked_mul(bits))
        .map(|total_bits| total_bits / 8)
        .ok_or_else(|| field("untile: w * h * bits overflows", w as u64))?;
    let row = bits; // bytes per 8-texel character line
    let cols = w / 8;
    let mut out = vec![0u8; total_bytes];
    let mut src = 0;
    for cy in 0..h.div_ceil(8) {
        let lines = (h - cy * 8).min(8);
        for cx in 0..cols {
            for r in 0..lines {
                let dst = ((cy * 8 + r) * w + cx * 8) * bits / 8;
                if let Some(s) = chars.get(src..src + row) {
                    out[dst..dst + row].copy_from_slice(s);
                }
                src += row;
            }
        }
    }
    Ok(out)
}

/// Index of pixel (`x`, `y`) of character data laid out as 8×8 characters, 4bpp low
/// nibble first; `None` past the data.
pub fn char_pixel(chars: &[u8], tile: usize, x: usize, y: usize, bpp: usize) -> Option<u8> {
    if bpp == 4 {
        let b = *chars.get(tile * 32 + y * 4 + x / 2)?;
        Some(if x & 1 == 1 { b >> 4 } else { b & 15 })
    } else {
        chars.get(tile * 64 + y * 8 + x).copied()
    }
}

/// A blank RGBA canvas.
pub fn canvas(w: usize, h: usize) -> Image {
    Image::new(w as u32, h as u32, vec![0u8; w * h * 4])
}

pub fn put(img: &mut Image, x: usize, y: usize, px: [u8; 4]) {
    if x < img.width as usize && y < img.height as usize {
        let o = (y * img.width as usize + x) * 4;
        img.rgba[o..o + 4].copy_from_slice(&px);
    }
}
