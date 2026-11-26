//! Texel decoding through the geometry engine's texture formats (`nds_g3d::tex`).
#[allow(unused_imports)]
use crate::prelude::*;
use formatkit_core::Image;
use nds_g3d::tex::{decode_texture, Decoded, TexFormat, TexParams};

use crate::{Error, Result, Texels};

/// TEXIMAGE_PARAM size code for a power-of-two dimension from 8 to 1024.
fn size_code(v: u16) -> Option<u32> {
    ((8..=1024).contains(&v) && v.is_power_of_two()).then(|| v.trailing_zeros() - 3)
}

/// The TEXIMAGE_PARAM word the geometry engine would get for `t` with the extra flag
/// bits `flags` (repeat, flip, color 0 transparent).
pub fn tex_image_param(t: &Texels, flags: u32) -> Result<u32> {
    let s = size_code(t.width).ok_or(Error::Invalid {
        what: "texture width",
        offset: 0,
        value: t.width as u64,
    })?;
    let h = size_code(t.height).ok_or(Error::Invalid {
        what: "texture height",
        offset: 0,
        value: t.height as u64,
    })?;
    Ok((flags & 0xe00f_0000) | (t.format & 7) << 26 | h << 23 | s << 20)
}

/// A 256-entry grey ramp (for indexed texels without a palette).
pub fn grey_palette(colors: usize) -> Vec<u8> {
    (0..colors)
        .flat_map(|i| {
            let v = (i * 31 / colors.saturating_sub(1).max(1)) as u16;
            (v | v << 5 | v << 10).to_le_bytes()
        })
        .collect()
}

/// Decode texels with an optional palette (BGR555 bytes) and, for 4×4-compressed
/// texels, the palette-index data. Indexed formats without a palette use a grey ramp.
pub fn decode(
    t: &Texels,
    palette: Option<&[u8]>,
    index: Option<&[u8]>,
    flags: u32,
) -> Result<Decoded> {
    let param = tex_image_param(t, flags)?;
    let p = TexParams {
        tex_image_param: param,
        extra_param: 0,
    };
    let texels = t.texels()?;
    let fmt = TexFormat::from_code(t.format);
    let grey;
    let pltt = match palette {
        Some(p) => p,
        None => {
            grey = grey_palette(fmt.palette_colors().max(2));
            &grey
        }
    };
    let pal_off = (fmt.palette_colors() > 0).then_some(0);
    let (tex, tex4x4) = if fmt == TexFormat::Comp4x4 {
        (&[][..], &texels[..])
    } else {
        (&texels[..], &[][..])
    };
    if fmt == TexFormat::Comp4x4 && index.is_none() {
        return Err(Error::Layout("4x4 texels need their palette index".into()));
    }
    decode_texture(p, tex, tex4x4, index.unwrap_or(&[]), pltt, pal_off)
        .map_err(|e| Error::Layout(format!("texel decode: {e}")))
}

/// A palette as a swatch image: 16 colors per row, `cell` pixels per color.
pub fn swatch(colors: &[u16], cell: u32) -> Image {
    let n = colors.len().max(1) as u32;
    let cols = n.min(16);
    let rows = n.div_ceil(16);
    let (w, h) = (cols * cell, rows * cell);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for (i, &c) in colors.iter().enumerate() {
        let (cx, cy) = (i as u32 % 16, i as u32 / 16);
        let e = |v: u16| ((v << 3) | (v >> 2)) as u8;
        let px = [e(c & 31), e((c >> 5) & 31), e((c >> 10) & 31), 255];
        for y in 0..cell {
            for x in 0..cell {
                let o = (((cy * cell + y) * w + cx * cell + x) * 4) as usize;
                rgba[o..o + 4].copy_from_slice(&px);
            }
        }
    }
    Image {
        width: w,
        height: h,
        rgba,
    }
}
