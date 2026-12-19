//! Neutral exports: palette swatches, character sheets and composed screens as RGBA
//! images, plus PNG encoding.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;
use formatkit_pixel::palette::{render_palette_swatch_into, PaletteSwatchLayout};
use formatkit_pixel::tilemap::{blit_indexed_tile_8x8, IndexedTileBlit};
use formatkit_pixel::{Alpha555Policy, BlitOptions, Pixel16Format, RgbaView, RgbaViewMut};

use crate::character::{Bpp, CharacterData};
use crate::error::{G2dError, Result};
use crate::palette::PaletteData;
use crate::screen::{ColorMode, ScreenData, ScreenFormat, ScreenLayout};

/// Largest image this crate renders (RGBA bytes), to bound allocations.
pub const MAX_RENDER_BYTES: usize = 64 << 20;

/// BGR555 to opaque RGBA (bit 15 ignored, as for BG/OBJ palettes).
pub fn color_rgba(c: u16) -> [u8; 4] {
    Pixel16Format::Bgr555(Alpha555Policy::Opaque).decode(c)
}

/// How palette lookups are rendered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaletteOptions {
    /// Color number 0 of every palette renders fully transparent (the hardware rule for
    /// BG and OBJ characters).
    pub transparent_zero: bool,
}

impl Default for PaletteOptions {
    fn default() -> Self {
        Self {
            transparent_zero: true,
        }
    }
}

/// An 8×8 character rendered to RGBA (64 pixels × 4 bytes).
pub type CharRgba = [u8; 256];

/// Render one character's palette indices with colors starting at `palette_base`.
/// Returns the RGBA pixels and how many lookups fell outside `colors` (rendered
/// transparent).
pub fn render_char(
    indices: &[u8; 64],
    colors: &[u16],
    palette_base: usize,
    opts: PaletteOptions,
) -> (CharRgba, usize) {
    let mut out = [0u8; 256];
    let mut missing = 0;
    for (i, &ix) in indices.iter().enumerate() {
        if ix == 0 && opts.transparent_zero {
            continue;
        }
        match colors.get(palette_base + ix as usize) {
            Some(&c) => out[i * 4..i * 4 + 4].copy_from_slice(&color_rgba(c)),
            None => missing += 1,
        }
    }
    (out, missing)
}

/// Copy a rendered character into `dst` at pixel (`x`, `y`) with optional flips,
/// skipping fully transparent pixels.
pub fn blit_char(dst: &mut Image, x: u32, y: u32, src: &CharRgba, h_flip: bool, v_flip: bool) {
    if let (Ok(mut dst_view), Ok(src_view)) =
        (RgbaViewMut::from_image(dst), RgbaView::new(src, 8, 8))
    {
        let _ = formatkit_pixel::blit_rgba(
            &mut dst_view,
            x,
            y,
            src_view,
            BlitOptions {
                h_flip,
                v_flip,
                scale: 1,
                transparent_zero_alpha: true,
            },
        );
    }
}

fn new_image(width: usize, height: usize) -> Result<Image> {
    let bytes = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(4))
        .filter(|&b| b <= MAX_RENDER_BYTES && b > 0)
        .ok_or_else(|| G2dError::Render(format!("image {width}x{height} is empty or too large")))?;
    Ok(Image {
        width: width as u32,
        height: height as u32,
        rgba: vec![0; bytes],
    })
}

/// A palette swatch: one `cell`×`cell` square per color, 16 colors per row (one row per
/// 16-color palette; a 256-color palette spans 16 rows).
pub fn palette_swatch(colors: &[u16], cell: u32) -> Result<Image> {
    let cell = cell.max(1);
    let rows = colors.len().div_ceil(16).max(1);
    let mut img = new_image(16 * cell as usize, rows * cell as usize)?;
    if !colors.is_empty() {
        let palette: Vec<[u8; 4]> = colors.iter().map(|&c| color_rgba(c)).collect();
        render_palette_swatch_into(&palette, PaletteSwatchLayout::new(16, cell), &mut img.rgba)
            .map_err(|e| G2dError::Render(e.to_string()))?;
    }
    Ok(img)
}

/// Palette swatch of a `PLTT` block's colors.
pub fn render_palette(palette: &PaletteData, cell: u32) -> Result<Image> {
    palette_swatch(&palette.colors, cell)
}

/// Layout of a character sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SheetOptions {
    /// Characters per row for 1D-mapped data (2D data uses its own width).
    pub columns: usize,
    /// Palette number: offset into the colors of `palette * 16` (4bpp) or
    /// `palette * 256` (8bpp, extended palettes).
    pub palette: usize,
    pub colors: PaletteOptions,
}

impl Default for SheetOptions {
    fn default() -> Self {
        Self {
            columns: 16,
            palette: 0,
            colors: PaletteOptions::default(),
        }
    }
}

/// A rendered image and the lookups that could not be satisfied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub image: Image,
    /// Screen entries naming a character past the end of the character data.
    pub missing_chars: usize,
    /// Pixels whose color number fell outside the palette.
    pub missing_colors: usize,
}

fn palette_stride(bpp: Bpp) -> usize {
    match bpp {
        Bpp::Four => 16,
        Bpp::Eight => 256,
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_indexed_tile(
    dst: &mut Image,
    x: u32,
    y: u32,
    indices: &[u8; 64],
    colors: &[u16],
    rgba_palette: &[[u8; 4]],
    palette_base: usize,
    h_flip: bool,
    v_flip: bool,
    opts: PaletteOptions,
) -> usize {
    let blit_opts = IndexedTileBlit {
        h_flip,
        v_flip,
        palette_base,
        transparent_zero: opts.transparent_zero,
    };
    if blit_indexed_tile_8x8(
        &mut dst.rgba,
        dst.width,
        dst.height,
        i64::from(x),
        i64::from(y),
        indices,
        rgba_palette,
        &blit_opts,
    )
    .is_ok()
    {
        return 0;
    }
    let (px, missing) = render_char(indices, colors, palette_base, opts);
    blit_char(dst, x, y, &px, h_flip, v_flip);
    missing
}

/// Render character data as a sheet. 2D-mapped (and bitmap-layout) data keeps its
/// declared width; 1D data is laid out `columns` characters per row.
pub fn render_character_sheet(
    chars: &CharacterData,
    colors: &[u16],
    opts: SheetOptions,
) -> Result<Rendered> {
    let count = chars.char_count();
    let (cols, rows) = match chars.size_in_chars() {
        Some((w, h)) if w > 0 && h > 0 => (w, h),
        _ => {
            let c = opts.columns.max(1).min(count.max(1));
            (c, count.div_ceil(c).max(1))
        }
    };
    let mut img = new_image(cols * 8, rows * 8)?;
    let rgba_palette: Vec<[u8; 4]> = colors.iter().map(|&c| color_rgba(c)).collect();
    let base = opts.palette * palette_stride(chars.bpp());
    let mut missing_colors = 0;
    if chars.is_direct() {
        // Two bytes per texel in bitmap order: BGR555 color, bit 15 opaque.
        let w = img.width as usize;
        for (i, t) in chars
            .data
            .chunks_exact(2)
            .take(w * img.height as usize)
            .enumerate()
        {
            let c = u16::from_le_bytes([t[0], t[1]]);
            let mut px = color_rgba(c & 0x7fff);
            px[3] = if c & 0x8000 != 0 { 255 } else { 0 };
            img.rgba[i * 4..i * 4 + 4].copy_from_slice(&px);
        }
        return Ok(Rendered {
            image: img,
            missing_chars: 0,
            missing_colors: 0,
        });
    }
    if chars.is_translucent() {
        // One byte per texel, in bitmap order: alpha in the high bits, the color number
        // in the low bits (alpha expanded to 5 bits, then 8, as the 3D engine does).
        let a3i5 = chars.pixel_format == crate::TexFmt::A3I5;
        let w = img.width as usize;
        for (i, &t) in chars.data.iter().take(w * img.height as usize).enumerate() {
            let (ci, a5) = if a3i5 {
                let a3 = u32::from(t >> 5);
                (usize::from(t & 0x1f), (a3 << 2) + (a3 >> 1))
            } else {
                (usize::from(t & 7), u32::from(t >> 3))
            };
            let Some(&c) = colors.get(base + ci) else {
                missing_colors += 1;
                continue;
            };
            let mut px = color_rgba(c);
            px[3] = ((a5 << 3) | (a5 >> 2)) as u8;
            img.rgba[i * 4..i * 4 + 4].copy_from_slice(&px);
        }
        return Ok(Rendered {
            image: img,
            missing_chars: 0,
            missing_colors,
        });
    }
    for i in 0..(cols * rows).min(count) {
        let Some(ix) = chars.char_indices(i, Some(cols)) else {
            continue;
        };
        missing_colors += blit_indexed_tile(
            &mut img,
            (i % cols * 8) as u32,
            (i / cols * 8) as u32,
            &ix,
            colors,
            &rgba_palette,
            base,
            false,
            false,
            opts.colors,
        );
    }
    Ok(Rendered {
        image: img,
        // A character-compressed set fills only the first cells of its declared sheet.
        missing_chars: (cols * rows).saturating_sub(count),
        missing_colors,
    })
}

/// Compose a screen from its entries, the character data and the (expanded) colors.
///
/// Text and affine-extended entries apply flips and the palette number: 16×16 mode uses
/// `palette * 16` into 4bpp characters, 256×16 mode uses `palette * 256` (extended
/// palettes), 256×1 ignores it. Affine entries are 8bpp names with no attributes.
/// Bitmap screens are drawn from their own pixels (`colors` for the palette form).
///
/// Entries are read in the screen's stored order ([`ScreenData::layout`]); use
/// [`render_screen_with_layout`] to override it.
pub fn render_screen(
    screen: &ScreenData,
    chars: Option<&CharacterData>,
    colors: &[u16],
    opts: PaletteOptions,
) -> Result<Rendered> {
    render_screen_with_layout(screen, chars, colors, opts, screen.layout())
}

/// [`render_screen`] with an explicit entry order.
pub fn render_screen_with_layout(
    screen: &ScreenData,
    chars: Option<&CharacterData>,
    colors: &[u16],
    opts: PaletteOptions,
    layout: ScreenLayout,
) -> Result<Rendered> {
    let (w, h) = (screen.width as usize, screen.height as usize);
    let mut img = new_image(w, h)?;
    let (mut missing_chars, mut missing_colors) = (0, 0);
    match screen.format {
        ScreenFormat::PaletteBitmap => {
            for (i, &ix) in screen.data.iter().enumerate().take(w * h) {
                if ix == 0 && opts.transparent_zero {
                    continue;
                }
                match colors.get(ix as usize) {
                    Some(&c) => img.rgba[i * 4..i * 4 + 4].copy_from_slice(&color_rgba(c)),
                    None => missing_colors += 1,
                }
            }
        }
        ScreenFormat::DirectBitmap => {
            for (i, c) in screen.data.chunks_exact(2).enumerate().take(w * h) {
                let c = u16::from_le_bytes([c[0], c[1]]);
                let px = Pixel16Format::Bgr555(Alpha555Policy::TopBitAlpha).decode(c);
                img.rgba[i * 4..i * 4 + 4].copy_from_slice(&px);
            }
        }
        _ => {
            let chars = chars.ok_or_else(|| {
                G2dError::Render("a character-based screen needs character data".into())
            })?;
            let rgba_palette: Vec<[u8; 4]> = colors.iter().map(|&c| color_rgba(c)).collect();
            let count = chars.char_count();
            let sheet_w = chars.size_in_chars().map(|(w, _)| w);
            let (wc, hc) = (screen.width_chars(), screen.height_chars());
            for y in 0..hc {
                for x in 0..wc {
                    let Some(e) = screen.entry_at(x, y, layout) else {
                        continue;
                    };
                    let name = e.char_name as usize;
                    if name >= count {
                        missing_chars += 1;
                        continue;
                    }
                    let Some(ix) = chars.char_indices(name, sheet_w) else {
                        missing_chars += 1;
                        continue;
                    };
                    let base = match (screen.format, screen.color_mode) {
                        (ScreenFormat::Affine, _) => 0,
                        (_, ColorMode::Color16x16) => e.palette as usize * 16,
                        (_, ColorMode::Color256x1) => 0,
                        (_, ColorMode::Color256x16) => e.palette as usize * 256,
                    };
                    missing_colors += blit_indexed_tile(
                        &mut img,
                        (x * 8) as u32,
                        (y * 8) as u32,
                        &ix,
                        colors,
                        &rgba_palette,
                        base,
                        e.h_flip,
                        e.v_flip,
                        opts,
                    );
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

/// Encode an image as PNG.
pub fn to_png(image: &Image) -> Result<Vec<u8>> {
    formatkit_image::encode_png_rgba(
        image,
        formatkit_image::PngEncodeOptions::STORED,
        MAX_RENDER_BYTES * 2,
    )
    .map_err(|e| G2dError::Render(e.to_string()))
}
