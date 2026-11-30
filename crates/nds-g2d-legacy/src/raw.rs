//! Headerless `ntexconv` outputs: NBF (NITRO Bg File) and NTF (NITRO Texture File).
//!
//! Documented (ntexconv manual 1.3.0, NITRO-SampleTools, §3.2–3.3; TXLib manual
//! NTR-06-0088-001-A3 §2.2.1; NitroSDK `makebanner` man page):
//! - NBF binary output is three files: `.nbfc` character data, `.nbfp` palette data,
//!   `.nbfs` screen data. BG kinds: `palette16`, `palette256`, `affine`,
//!   `palette256x16`, `palette256Bmp`, `direct`, `big256Bmp` (Table 3-5).
//! - NBF screen data is row-major ("left to right, rows top to bottom", the affine order)
//!   for every text kind; wider than 256 pixels needs program-side adjustment (Table 3-7).
//! - Without `-bgnap` the palette is padded with black to 16 colors (palette16) or 256
//!   colors (palette256, palette256x16, affine) (§4.3).
//! - The banner icon is a 4×4-character (32×32) palette16 image, `.nbfc` + `.nbfp`.
//! - NTF binary output is "raw data with no header": `.ntft` texels, `.ntfp` palette,
//!   `.ntfi` 4×4 palette-index data. Formats: palette4, palette16, palette256, tex4x4,
//!   a3i5, a5i3, direct. Image sizes are 8…1024 per side (powers of two) unless `-nal`.
//!
//! Because nothing records the format or the dimensions, this module has a typed model
//! for each file plus **inference rules** (marked *inferred* below) that pick a shape
//! from a set of files with the same base name.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::framing::field;
use formatkit_core::Image;
use nds_g2d::{Bpp, G2dError, Result, ScreenEntry};

/// Largest palette a raw file can carry: 16 extended palettes of 256 colors.
pub const MAX_PALETTE_COLORS: usize = 4096;

/// The body of a file that starts with a `u32` byte count of the rest, if `data` has that
/// form (*corpus-derived*: one engine stores whole NBF sets this way; ntexconv output has
/// no header).
pub fn strip_size_prefix(data: &[u8]) -> Option<&[u8]> {
    let n = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
    (n > 0 && n == data.len() - 4).then(|| &data[4..])
}

/// `u16 width, u16 height` (characters) when `data` is exactly that header plus
/// `width * height` 16-bit entries.
fn screen_dims(data: &[u8]) -> Option<(u16, u16)> {
    let w = u16::from_le_bytes(data.get(..2)?.try_into().ok()?);
    let h = u16::from_le_bytes(data.get(2..4)?.try_into().ok()?);
    (w > 0 && h > 0 && w as usize * h as usize * 2 == data.len() - 4).then_some((w, h))
}

fn with_prefix(prefixed: bool, body: Vec<u8>) -> Vec<u8> {
    if !prefixed {
        return body;
    }
    let mut out = (body.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(&body);
    out
}

/// `.nbfp` / `.ntfp`: BGR555 colors, nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawPalette {
    pub colors: Vec<u16>,
    /// Stored after a `u32` byte count ([`strip_size_prefix`]).
    pub prefixed: bool,
}

impl RawPalette {
    /// Strict: an even, non-zero length of at most [`MAX_PALETTE_COLORS`] colors.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.is_empty() || !data.len().is_multiple_of(2) || data.len() / 2 > MAX_PALETTE_COLORS {
            return Err(field("raw palette size", data.len() as u64));
        }
        Ok(Self {
            colors: data
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect(),
            prefixed: false,
        })
    }

    /// [`RawPalette::parse`] of the body after a `u32` byte count.
    pub fn parse_prefixed(data: &[u8]) -> Result<Self> {
        let body = strip_size_prefix(data).ok_or(field("size prefix", data.len() as u64))?;
        Ok(Self {
            prefixed: true,
            ..Self::parse(body)?
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        with_prefix(
            self.prefixed,
            self.colors.iter().flat_map(|c| c.to_le_bytes()).collect(),
        )
    }
}

/// `.nbfc`: 8×8 characters (32 bytes at 4bpp, 64 at 8bpp), or a bitmap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawCharacters {
    pub data: Vec<u8>,
    /// Stored after a `u32` byte count ([`strip_size_prefix`]).
    pub prefixed: bool,
    /// A text-tool end marker after the characters ([`TEXT_TRAILERS`]), kept as stored;
    /// empty for converter output.
    pub trailer: Vec<u8>,
}

/// End markers found after whole characters (*corpus-derived*): a DOS end-of-file byte
/// (`0x1A`) or a CR LF pair, as appended by a text-mode copy or edit of the converter
/// output. ntexconv writes neither, and no module of the titles that ship such files
/// opens them by name, so the bytes are kept verbatim and not drawn.
pub const TEXT_TRAILERS: [&[u8]; 2] = [&[0x1A], b"\r\n"];

impl RawCharacters {
    /// Strict: a non-zero multiple of 32 bytes (one 4bpp character), optionally followed
    /// by one of the [`TEXT_TRAILERS`].
    pub fn parse(data: &[u8]) -> Result<Self> {
        let trailer = TEXT_TRAILERS
            .iter()
            .find(|t| data.len() > t.len() && data.ends_with(t))
            .filter(|t| (data.len() - t.len()).is_multiple_of(32))
            .map_or(&[][..], |t| &t[..]);
        let body = &data[..data.len() - trailer.len()];
        if body.is_empty() || !body.len().is_multiple_of(32) {
            return Err(field("nbfc size", data.len() as u64));
        }
        Ok(Self {
            data: body.to_vec(),
            prefixed: false,
            trailer: trailer.to_vec(),
        })
    }

    /// [`RawCharacters::parse`] of the body after a `u32` byte count.
    pub fn parse_prefixed(data: &[u8]) -> Result<Self> {
        let body = strip_size_prefix(data).ok_or(field("size prefix", data.len() as u64))?;
        Ok(Self {
            prefixed: true,
            ..Self::parse(body)?
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut body = self.data.clone();
        body.extend_from_slice(&self.trailer);
        with_prefix(self.prefixed, body)
    }

    /// Characters at `bpp`.
    pub fn char_count(&self, bpp: Bpp) -> usize {
        self.data.len() / bpp.char_bytes()
    }
}

/// `.nbfs`: screen entries (`u16` text/affine-extended, `u8` affine) or bitmap pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawScreen {
    pub data: Vec<u8>,
    /// Stored after a `u32` byte count ([`strip_size_prefix`]).
    pub prefixed: bool,
    /// Stored after `u16 width, u16 height` in characters, with `width * height` 16-bit
    /// entries following (*corpus-derived*: the screen file of a size-prefixed set).
    pub dims: Option<(u16, u16)>,
}

impl RawScreen {
    /// Strict: non-empty.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.is_empty() {
            return Err(field("nbfs size", 0));
        }
        Ok(Self {
            data: data.to_vec(),
            prefixed: false,
            dims: None,
        })
    }

    /// [`RawScreen::parse`] of the body after a `u32` byte count, or after a
    /// `u16 width, u16 height` (characters) header that matches the entry count.
    pub fn parse_prefixed(data: &[u8]) -> Result<Self> {
        if let Some(body) = strip_size_prefix(data) {
            return Ok(Self {
                prefixed: true,
                ..Self::parse(body)?
            });
        }
        let (w, h) = screen_dims(data).ok_or(field("screen header", data.len() as u64))?;
        Ok(Self {
            dims: Some((w, h)),
            ..Self::parse(&data[4..])?
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        if let Some((w, h)) = self.dims {
            let mut out = w.to_le_bytes().to_vec();
            out.extend_from_slice(&h.to_le_bytes());
            out.extend_from_slice(&self.data);
            return out;
        }
        with_prefix(self.prefixed, self.data.clone())
    }

    /// The data as `u16` text entries (an odd trailing byte is ignored).
    pub fn text_entries(&self) -> Vec<ScreenEntry> {
        self.data
            .chunks_exact(2)
            .map(|c| ScreenEntry::from_u16(u16::from_le_bytes([c[0], c[1]])))
            .collect()
    }
}

/// The NBF BG kinds of ntexconv Table 3-5 this module can tell apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NbfKind {
    /// Text BG, 16-color characters, 16-bit entries.
    Palette16,
    /// Text BG, 256-color characters, 16-bit entries.
    Palette256,
    /// 256 colors × 16 palettes, 16-bit entries.
    Palette256x16,
    /// Affine BG: 256-color characters, 8-bit entries.
    Affine,
    /// 256-color bitmap BG: the screen file holds one byte per pixel.
    Palette256Bmp,
    /// Direct-color bitmap BG: the screen file holds BGR555 pixels.
    Direct,
    /// Characters (and palette) with no screen: OBJ use or a banner icon (§7.1, §8).
    CharactersOnly,
    /// A text screen whose `.nbfc` is not in the set (shipped separately or shared);
    /// not renderable on its own.
    ScreenOnly,
}

impl NbfKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Palette16 => "palette16",
            Self::Palette256 => "palette256",
            Self::Palette256x16 => "palette256x16",
            Self::Affine => "affine",
            Self::Palette256Bmp => "palette256Bmp",
            Self::Direct => "direct",
            Self::CharactersOnly => "characters",
            Self::ScreenOnly => "screen_only",
        }
    }
}

/// The inferred shape of an NBF set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NbfShape {
    pub kind: NbfKind,
    pub bpp: Bpp,
    /// Width and height in pixels.
    pub width: u32,
    pub height: u32,
    /// Bytes of the screen file beyond `width * height` units (non-ntexconv padding).
    pub screen_extra: usize,
    /// How each choice was made.
    pub notes: Vec<String>,
}

/// One NBF set: the files sharing a base name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NbfSet {
    pub palette: Option<RawPalette>,
    pub characters: Option<RawCharacters>,
    pub screen: Option<RawScreen>,
}

/// Candidate widths (in characters) for a row-major screen of `units` entries: the
/// common BG widths and 4:3 widths that divide the entry count (*inferred*).
fn width_candidates(units: usize) -> Vec<usize> {
    let mut v: Vec<usize> = [32, 64, 128, 16, 20, 24, 30, 40, 48, 8]
        .into_iter()
        .filter(|&w| units.is_multiple_of(w) && units / w >= 1)
        .collect();
    if v.is_empty() {
        // No common width divides it: the 4:3-closest divisor up to 64.
        let best = (1..=64usize.min(units.max(1)))
            .filter(|w| units.is_multiple_of(*w))
            .min_by(|&a, &b| {
                let r = |w: usize| ((w as f64 / (units / w) as f64) / (4.0 / 3.0)).ln().abs();
                r(a).total_cmp(&r(b))
            })
            .unwrap_or(1);
        v.push(best);
    }
    v
}

/// Mean color difference across the horizontal tile seams of a screen laid out
/// `wc` characters wide: the bottom pixel row of each character against the top row of
/// the character below (flips applied). Lower is smoother.
fn seam_cost(entries: &[ScreenEntry], wc: usize, chars: &[u8], bpp: Bpp, colors: &[u16]) -> f64 {
    let n = bpp.char_bytes();
    let row = |e: &ScreenEntry, bottom: bool| -> Option<[u32; 8]> {
        let src = chars.get(e.char_name as usize * n..e.char_name as usize * n + n)?;
        let y = if bottom != e.v_flip { 7 } else { 0 };
        let mut out = [0u32; 8];
        for x in 0..8 {
            let px = match bpp {
                Bpp::Four => {
                    let b = src[y * 4 + x / 2];
                    if x % 2 == 0 {
                        b & 15
                    } else {
                        b >> 4
                    }
                }
                Bpp::Eight => src[y * 8 + x],
            };
            let base = if bpp == Bpp::Four {
                e.palette as usize * 16
            } else {
                0
            };
            let c = colors.get(base + px as usize).copied().unwrap_or(px as u16);
            let rgb = (c & 31) as u32 + ((c >> 5) & 31) as u32 + ((c >> 10) & 31) as u32;
            out[if e.h_flip { 7 - x } else { x }] = rgb;
        }
        Some(out)
    };
    let (mut sum, mut count) = (0u64, 0u64);
    let hc = entries.len() / wc.max(1);
    for y in 0..hc.saturating_sub(1) {
        for x in 0..wc {
            let (a, b) = (&entries[y * wc + x], &entries[(y + 1) * wc + x]);
            if let (Some(r0), Some(r1)) = (row(a, true), row(b, false)) {
                for i in 0..8 {
                    sum += (r0[i] as i64 - r1[i] as i64).unsigned_abs();
                }
                count += 8;
            }
        }
    }
    if count == 0 {
        f64::MAX
    } else {
        sum as f64 / count as f64
    }
}

impl NbfSet {
    /// Read a set from its files (each optional; a file that does not parse is left out).
    /// The plain ntexconv reading is used unless the character file only parses after a
    /// `u32` byte count, the palette carries one too and the screen carries one or a
    /// `u16 width, u16 height` header (*corpus-derived* engine wrapper): then the whole
    /// set is read prefixed, and a screen header fixes the width. Returns the set and whether
    /// it was read prefixed.
    pub fn from_files(
        palette: Option<&[u8]>,
        characters: Option<&[u8]>,
        screen: Option<&[u8]>,
    ) -> (Self, bool) {
        let prefixed = characters.is_some_and(|c| {
            RawCharacters::parse(c).is_err() && RawCharacters::parse_prefixed(c).is_ok()
        }) && palette.is_none_or(|d| strip_size_prefix(d).is_some())
            && screen.is_none_or(|d| strip_size_prefix(d).is_some() || screen_dims(d).is_some());
        let set = if prefixed {
            Self {
                palette: palette.and_then(|d| RawPalette::parse_prefixed(d).ok()),
                characters: characters.and_then(|d| RawCharacters::parse_prefixed(d).ok()),
                screen: screen.and_then(|d| RawScreen::parse_prefixed(d).ok()),
            }
        } else {
            Self {
                palette: palette.and_then(|d| RawPalette::parse(d).ok()),
                characters: characters.and_then(|d| RawCharacters::parse(d).ok()),
                screen: screen.and_then(|d| RawScreen::parse(d).ok()),
            }
        };
        (set, prefixed)
    }

    /// *Inferred* shape. Rules, in order:
    /// 1. No screen: characters only; 4bpp when the palette has at most 16 colors (or
    ///    there is no palette and the size is not a multiple of 64), else 8bpp. Laid out
    ///    16 characters per row, or 4 for a 512-byte 4bpp file (the banner icon).
    /// 2. Screen but no characters: a bitmap BG when it holds at least 48 rows of 256
    ///    pixels; one byte per pixel with a palette (`palette256Bmp`), two without
    ///    (`direct`); 256 pixels wide. Smaller screens are text screens whose characters
    ///    are not in the set.
    /// 3. Screen and characters: 16-bit entries. 4bpp when the palette has at most 16
    ///    colors, or when the largest character name only fits the 4bpp count; else
    ///    8bpp; but 4bpp again when entries use palette numbers the palette cannot hold
    ///    as 256-color palettes. 8bpp is `palette256x16` when entries use palette
    ///    numbers above 0, else `palette256`. A screen of one byte per position whose
    ///    names all fit is `affine` only when 16-bit reading names characters that do not
    ///    exist.
    /// 4. Width: the files keep row-major order but not the width. Among the common BG
    ///    widths that divide the entry count, the one whose rendered rows join most
    ///    smoothly across character seams wins; 32 characters (the screen width) wins
    ///    ties.
    pub fn infer(&self) -> Result<NbfShape> {
        let pal_colors = self.palette.as_ref().map(|p| p.colors.len());
        let mut notes = Vec::new();
        match (&self.characters, &self.screen) {
            (None, None) => Err(G2dError::MissingBlock("nbfc or nbfs")),
            (Some(c), None) => {
                let bpp = match pal_colors {
                    Some(n) if n <= 16 => Bpp::Four,
                    Some(_) => Bpp::Eight,
                    None if c.data.len() % 64 != 0 => Bpp::Four,
                    None => Bpp::Eight,
                };
                notes.push(format!("bpp from palette colors {pal_colors:?}"));
                let n = c.char_count(bpp).max(1);
                let cols = if bpp == Bpp::Four && n == 16 {
                    4
                } else {
                    16.min(n)
                };
                let rows = n.div_ceil(cols);
                Ok(NbfShape {
                    kind: NbfKind::CharactersOnly,
                    bpp,
                    width: (cols * 8) as u32,
                    height: (rows * 8) as u32,
                    screen_extra: 0,
                    notes,
                })
            }
            (None, Some(s)) if s.data.len() < 256 * 48 => {
                // Too small for a bitmap of 48 or more 256-pixel rows: a text screen
                // whose characters are elsewhere (*inferred*).
                let units = s.data.len() / 2;
                let wc = width_candidates(units)[0];
                notes.push("no nbfc and too small for a bitmap: text screen only".into());
                Ok(NbfShape {
                    kind: NbfKind::ScreenOnly,
                    bpp: Bpp::Four,
                    width: (wc * 8) as u32,
                    height: ((units / wc).max(1) * 8) as u32,
                    screen_extra: s.data.len() - wc * (units / wc) * 2,
                    notes,
                })
            }
            (None, Some(s)) => {
                let (kind, unit) = if pal_colors.is_some() {
                    (NbfKind::Palette256Bmp, 1)
                } else {
                    (NbfKind::Direct, 2)
                };
                let px = s.data.len() / unit;
                let w = 256usize.min(px.max(1));
                let h = (px / w).max(1);
                notes.push("bitmap BG, 256 pixels wide (inferred)".into());
                Ok(NbfShape {
                    kind,
                    bpp: Bpp::Eight,
                    width: w as u32,
                    height: h as u32,
                    screen_extra: s.data.len() - w * h * unit,
                    notes,
                })
            }
            (Some(c), Some(s)) => {
                let entries = s.text_entries();
                let max_name = entries
                    .iter()
                    .map(|e| e.char_name as usize)
                    .max()
                    .unwrap_or(0);
                let uses_pal = entries.iter().any(|e| e.palette != 0);
                let n4 = c.char_count(Bpp::Four);
                let n8 = c.char_count(Bpp::Eight);
                let even8 = c.data.len() % 64 == 0;
                let max_pal = entries
                    .iter()
                    .map(|e| e.palette as usize)
                    .max()
                    .unwrap_or(0);
                let bpp = match pal_colors {
                    Some(n) if n <= 16 => Bpp::Four,
                    _ if !even8 => Bpp::Four,
                    _ if max_name >= n8 && max_name < n4 => Bpp::Four,
                    // 256×16 needs 256 colors per palette number; fewer means 16-color
                    // palettes.
                    Some(n) if uses_pal && n < 256 * (max_pal + 1) => Bpp::Four,
                    _ => Bpp::Eight,
                };
                notes.push(format!(
                    "bpp {bpp:?}: palette {pal_colors:?}, max name {max_name}, chars4 {n4}, chars8 {n8}"
                ));
                let mut kind = match bpp {
                    Bpp::Four => NbfKind::Palette16,
                    Bpp::Eight if uses_pal => NbfKind::Palette256x16,
                    Bpp::Eight => NbfKind::Palette256,
                };
                let mut unit = 2;
                if bpp == Bpp::Eight && max_name >= n8 {
                    let max8 = s.data.iter().copied().max().unwrap_or(0) as usize;
                    if max8 < n8 && n8 <= 256 {
                        kind = NbfKind::Affine;
                        unit = 1;
                        notes.push("16-bit names overflow; 8-bit names fit: affine".into());
                    }
                }
                let units = s.data.len() / unit;
                let cands = match s.dims {
                    Some((w, _)) if unit == 2 => vec![w as usize],
                    _ => width_candidates(units),
                };
                let colors: Vec<u16> = self
                    .palette
                    .as_ref()
                    .map(|p| p.colors.clone())
                    .unwrap_or_default();
                let all: Vec<ScreenEntry> = if unit == 1 {
                    s.data
                        .iter()
                        .map(|&v| ScreenEntry {
                            char_name: v as u16,
                            ..Default::default()
                        })
                        .collect()
                } else {
                    entries.clone()
                };
                // The candidate with the smoothest seams; 32 wins ties and small leads
                // (within 2%), since the DS screen is 32 characters wide.
                let costs: Vec<(usize, f64)> = cands
                    .iter()
                    .map(|&w| (w, seam_cost(&all, w, &c.data, bpp, &colors)))
                    .collect();
                let best = costs
                    .iter()
                    .copied()
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .unwrap_or((32, 0.0));
                let wc = match costs.iter().find(|(w, _)| *w == 32) {
                    Some(&(_, c32)) if c32 <= best.1 * 1.02 => 32,
                    _ => best.0,
                };
                let hc = units / wc;
                notes.push(if s.dims.is_some() {
                    format!("{wc} characters wide (screen header)")
                } else {
                    format!("{wc} characters wide (inferred from seam smoothness over {cands:?})")
                });
                Ok(NbfShape {
                    kind,
                    bpp,
                    width: (wc * 8) as u32,
                    height: (hc.max(1) * 8) as u32,
                    screen_extra: s.data.len() - wc * hc * unit,
                    notes,
                })
            }
        }
    }

    /// Render the set with its inferred shape.
    pub fn render(&self, shape: &NbfShape) -> Result<nds_g2d::Rendered> {
        let colors: Vec<u16> = self
            .palette
            .as_ref()
            .map(|p| p.colors.clone())
            .unwrap_or_else(|| crate::render::gray_ramp(shape.bpp));
        let opts = nds_g2d::PaletteOptions::default();
        match shape.kind {
            NbfKind::ScreenOnly => Err(G2dError::MissingBlock("nbfc")),
            NbfKind::CharactersOnly => {
                let c = self
                    .characters
                    .as_ref()
                    .ok_or(G2dError::MissingBlock("nbfc"))?;
                let chars = nds_g2d::CharacterData::new_1d(
                    shape.bpp,
                    nds_g2d::Mapping::Char1d32k,
                    c.data.clone(),
                );
                nds_g2d::render_character_sheet(
                    &chars,
                    &colors,
                    nds_g2d::SheetOptions {
                        columns: (shape.width / 8) as usize,
                        ..Default::default()
                    },
                )
            }
            NbfKind::Palette256Bmp | NbfKind::Direct => {
                let s = self.screen.as_ref().ok_or(G2dError::MissingBlock("nbfs"))?;
                let unit = if shape.kind == NbfKind::Direct { 2 } else { 1 };
                let n = (shape.width * shape.height) as usize * unit;
                let screen = nds_g2d::ScreenData {
                    width: shape.width as u16,
                    height: shape.height as u16,
                    color_mode: nds_g2d::ColorMode::Color256x1,
                    format: if unit == 2 {
                        nds_g2d::ScreenFormat::DirectBitmap
                    } else {
                        nds_g2d::ScreenFormat::PaletteBitmap
                    },
                    data: s.data[..n.min(s.data.len())].to_vec(),
                    tail: Vec::new(),
                };
                nds_g2d::render_screen(&screen, None, &colors, opts)
            }
            _ => {
                let s = self.screen.as_ref().ok_or(G2dError::MissingBlock("nbfs"))?;
                let c = self
                    .characters
                    .as_ref()
                    .ok_or(G2dError::MissingBlock("nbfc"))?;
                let (format, color_mode, unit) = match shape.kind {
                    NbfKind::Palette16 => (
                        nds_g2d::ScreenFormat::Text,
                        nds_g2d::ColorMode::Color16x16,
                        2,
                    ),
                    NbfKind::Palette256 => (
                        nds_g2d::ScreenFormat::Text,
                        nds_g2d::ColorMode::Color256x1,
                        2,
                    ),
                    NbfKind::Palette256x16 => (
                        nds_g2d::ScreenFormat::Text,
                        nds_g2d::ColorMode::Color256x16,
                        2,
                    ),
                    _ => (
                        nds_g2d::ScreenFormat::Affine,
                        nds_g2d::ColorMode::Color256x1,
                        1,
                    ),
                };
                let n = (shape.width / 8 * shape.height / 8) as usize * unit;
                let screen = nds_g2d::ScreenData {
                    width: shape.width as u16,
                    height: shape.height as u16,
                    color_mode,
                    format,
                    data: s.data[..n.min(s.data.len())].to_vec(),
                    tail: Vec::new(),
                };
                let chars = nds_g2d::CharacterData::new_1d(
                    shape.bpp,
                    nds_g2d::Mapping::Char1d32k,
                    c.data.clone(),
                );
                // ntexconv screens are row-major whatever the width (Table 3-7).
                nds_g2d::render_screen_with_layout(
                    &screen,
                    Some(&chars),
                    &colors,
                    opts,
                    nds_g2d::ScreenLayout::Linear,
                )
            }
        }
    }
}

/// `.ntft`: texel data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawTexels {
    pub data: Vec<u8>,
}

impl RawTexels {
    /// Any non-empty length. The file is the texel bytes and nothing else; `-nal`
    /// output keeps the source image's size, so neither a power-of-two size nor word
    /// alignment is guaranteed (shipped files of odd lengths occur, next to a palette
    /// that gives them a 4-bit format).
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.is_empty() {
            return Err(field("ntft size", 0));
        }
        Ok(Self {
            data: data.to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.data.clone()
    }
}

/// `.ntfi`: 4×4 compressed texture palette-index data, one `u16` per 4×4 block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawPaletteIndex {
    pub data: Vec<u8>,
}

impl RawPaletteIndex {
    /// Strict: an even length.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !data.len().is_multiple_of(2) {
            return Err(field("ntfi size", data.len() as u64));
        }
        Ok(Self {
            data: data.to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.data.clone()
    }
}

/// One NTF set.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NtfSet {
    pub texels: Option<RawTexels>,
    /// `.ntfp` may be empty (0 bytes) for direct textures; kept as bytes so it writes
    /// back exactly.
    pub palette: Option<Vec<u8>>,
    pub index: Option<RawPaletteIndex>,
}

/// The inferred format and size of an NTF texture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NtfShape {
    pub format: nds_g3d::tex::TexFormat,
    pub width: u32,
    pub height: u32,
    /// Texel bytes beyond `width * height` texels (not a power-of-two size).
    pub texel_extra: usize,
    pub notes: Vec<String>,
}

fn log2_size(v: usize) -> Option<u32> {
    (3..=10).find(|&k| 1usize << k == v)
}

/// Power-of-two `(w, h)` with `w * h == texels`, `w >= h`, as square as possible.
fn pow2_dims(texels: usize) -> Option<(usize, usize)> {
    let mut best = None;
    for hk in 3..=10u32 {
        let h = 1usize << hk;
        if !texels.is_multiple_of(h) {
            continue;
        }
        let w = texels / h;
        if w >= h && log2_size(w).is_some() {
            best = Some((w, h));
        }
    }
    best
}

impl NtfSet {
    fn palette_colors(&self) -> usize {
        self.palette.as_ref().map_or(0, |p| p.len() / 2)
    }

    /// *Inferred* shape. Rules:
    /// 1. `.ntfi` present and exactly half the size of `.ntft`: tex4x4 (2 bits per
    ///    texel, one 16-bit index per 4×4 block). A `.ntfi` of any other size is ignored.
    /// 2. No palette (or an empty one): direct (16 bits per texel).
    /// 3. Otherwise the palette size bounds the format (TXLib writes only the colors a
    ///    texture uses, so palettes are often short): ≤4 colors palette4, ≤8 a5i3 or
    ///    palette16, ≤16 palette16, ≤32 a3i5 or palette256, else palette256. Between the
    ///    two 8-bit candidates, the one whose color indices all fall inside the palette
    ///    wins (a3i5/a5i3 keep alpha in the top bits); between a5i3 and palette16 the
    ///    texel count must give power-of-two sides.
    /// 4. Sides are powers of two from 8 to 1024, `w >= h`, as square as possible.
    pub fn infer(&self) -> Result<NtfShape> {
        use nds_g3d::tex::TexFormat as F;
        let t = self.texels.as_ref().ok_or(G2dError::MissingBlock("ntft"))?;
        let n = self.palette_colors();
        let mut notes = Vec::new();
        let is_4x4 = self
            .index
            .as_ref()
            .is_some_and(|i| !i.data.is_empty() && i.data.len() * 2 == t.data.len());
        if self.index.is_some() && !is_4x4 {
            notes.push("ntfi present but not half the ntft size: ignored".into());
        }
        let cands: Vec<F> = if is_4x4 {
            vec![F::Comp4x4]
        } else if n == 0 {
            vec![F::Direct]
        } else if n <= 4 {
            vec![F::Pltt4, F::Pltt16, F::Pltt256]
        } else if n <= 8 {
            vec![F::A5I3, F::Pltt16, F::Pltt256]
        } else if n <= 16 {
            vec![F::Pltt16, F::Pltt256]
        } else if n <= 32 {
            vec![F::A3I5, F::Pltt256]
        } else {
            vec![F::Pltt256]
        };
        let fits = |f: F| -> bool {
            match f {
                F::Pltt256 => t.data.iter().all(|&b| (b as usize) < n.max(1)),
                F::A3I5 => t.data.iter().all(|&b| ((b & 0x1f) as usize) < n),
                F::A5I3 => t.data.iter().all(|&b| ((b & 7) as usize) < n),
                F::Pltt16 => t
                    .data
                    .iter()
                    .all(|&b| ((b & 15) as usize) < n.max(1) && ((b >> 4) as usize) < n.max(1)),
                _ => true,
            }
        };
        let dims = |f: F| pow2_dims(t.data.len() * 8 / f.bits_per_texel().max(1));
        let format = cands
            .iter()
            .copied()
            .find(|&f| fits(f) && dims(f).is_some())
            .or_else(|| cands.iter().copied().find(|&f| dims(f).is_some()))
            .unwrap_or(cands[0]);
        notes.push(format!("format {} from {n} palette colors", format.name()));
        let texels = t.data.len() * 8 / format.bits_per_texel().max(1);
        let (w, h, extra) = match pow2_dims(texels) {
            Some((w, h)) => (w, h, 0),
            None => {
                // Not a power-of-two size (`-nal`): take the largest power-of-two area
                // inside and report the rest.
                let mut area = 64;
                while area * 2 <= texels {
                    area *= 2;
                }
                let (w, h) = pow2_dims(area).unwrap_or((8, 8));
                notes.push("texel count is not a power-of-two area".into());
                let used = w * h * format.bits_per_texel() / 8;
                (w, h, t.data.len().saturating_sub(used))
            }
        };
        if texels < 64 {
            // An 8×8 texture is the smallest the hardware has.
            return Err(field(
                if n == 0 {
                    "ntft texel count (no ntfp, read as direct)"
                } else {
                    "ntft texel count"
                },
                texels as u64,
            ));
        }
        notes.push(format!("{w}x{h} (inferred: powers of two, w >= h)"));
        Ok(NtfShape {
            format,
            width: w as u32,
            height: h as u32,
            texel_extra: extra,
            notes,
        })
    }

    /// Decode with the inferred shape (color 0 opaque: the files do not say whether it
    /// is transparent).
    pub fn render(&self, shape: &NtfShape) -> Result<Image> {
        use nds_g3d::tex::{decode_texture, TexFormat as F, TexParams};
        let t = self.texels.as_ref().ok_or(G2dError::MissingBlock("ntft"))?;
        let code = |v: u32| (v / 8).trailing_zeros();
        let fmt = match shape.format {
            F::None => 0,
            F::A3I5 => 1,
            F::Pltt4 => 2,
            F::Pltt16 => 3,
            F::Pltt256 => 4,
            F::Comp4x4 => 5,
            F::A5I3 => 6,
            F::Direct => 7,
        };
        let p = TexParams {
            tex_image_param: (code(shape.width) << 20) | (code(shape.height) << 23) | (fmt << 26),
            extra_param: 0,
        };
        let pal = self.palette.clone().unwrap_or_default();
        let idx = self
            .index
            .as_ref()
            .map(|i| i.data.clone())
            .unwrap_or_default();
        let pal_off = (shape.format.palette_colors() > 0).then_some(0);
        let d = decode_texture(p, &t.data, &t.data, &idx, &pal, pal_off)
            .map_err(|e| G2dError::Render(e.to_string()))?;
        Ok(d.image)
    }
}
