//! Neutral exports: PNG glyph sheet, JSON metrics and mapping, BDF 2.1.
#[allow(unused_imports)]
use crate::prelude::*;
use core::fmt::Write as _;

use crate::encoding::code_to_char;
use crate::render::ink_ramp;
use crate::{Encoding, Font, FontBlock};
use formatkit_core::{Error, Image, Result};
use serde_json::{json, Value};

/// Glyph sheet layout.
#[derive(Debug, Clone)]
pub struct SheetOptions {
    /// Glyphs per row.
    pub columns: usize,
    /// Integer upscale factor.
    pub scale: u32,
    /// Draw a baseline tick and a glyph-width bar under every cell.
    pub metrics: bool,
}

impl Default for SheetOptions {
    fn default() -> Self {
        Self {
            columns: 16,
            scale: 1,
            metrics: true,
        }
    }
}

const GRID: [u8; 4] = [0xC0, 0xC0, 0xC0, 0xFF];
const BASELINE: [u8; 4] = [0xE0, 0x30, 0x30, 0xFF];
const WIDTH_OWN: [u8; 4] = [0x30, 0x70, 0xE0, 0xFF];
const WIDTH_DEFAULT: [u8; 4] = [0xA0, 0xA0, 0xE0, 0xFF];
const MAX_SHEET_PIXELS: usize = 64 * 1024 * 1024;

/// Every glyph, in index order, on a grid. Each slot is the cell (as stored, so rotated
/// fonts appear rotated), a 1-pixel grid line, and with `metrics` a red tick on the
/// left grid line at the baseline row and a bar under the cell spanning the glyph width
/// (blue: own width entry, pale: default width).
pub fn glyph_sheet(font: &Font, opts: &SheetOptions) -> Result<Image> {
    let g = font.glyphs();
    let n = g.glyph_count().max(1);
    let cols = opts.columns.clamp(1, n);
    let rows = n.div_ceil(cols);
    let (cw, ch) = (g.cell_width as usize, g.cell_height as usize);
    let extra = if opts.metrics { 2 } else { 0 };
    let (sw, sh) = (cw + 1, ch + 1 + extra);
    let (w, h) = (cols * sw + 1, rows * sh + 1);
    let s = opts.scale.max(1) as usize;
    if w.saturating_mul(h).saturating_mul(s * s) > MAX_SHEET_PIXELS {
        return Err(Error::ResourceLimit {
            resource: "glyph sheet pixels",
            requested: (w * h * s * s) as u64,
            limit: MAX_SHEET_PIXELS as u64,
        });
    }
    let mut px = vec![[255u8; 4]; w * h];
    for y in 0..h {
        for x in 0..w {
            if x % sw == 0 || y % sh == 0 {
                px[y * w + x] = GRID;
            }
        }
    }
    let ramp = ink_ramp(g.bpp);
    for i in 0..g.glyph_count() {
        let (ox, oy) = ((i % cols) * sw + 1, (i / cols) * sh + 1);
        if let Some(vals) = g.glyph_pixels(i) {
            for yy in 0..ch {
                for xx in 0..cw {
                    let v = vals[yy * cw + xx];
                    if v != 0 {
                        px[(oy + yy) * w + ox + xx] = ramp[v as usize - 1];
                    }
                }
            }
        }
        if opts.metrics {
            let bl = g.baseline_pos as i64;
            if (0..ch as i64).contains(&bl) {
                px[(oy + bl as usize) * w + ox - 1] = BASELINE;
            }
            let own = font.own_widths(i as u16);
            let wd = own.unwrap_or(font.info().default_width);
            let color = if own.is_some() {
                WIDTH_OWN
            } else {
                WIDTH_DEFAULT
            };
            for xx in 0..(wd.glyph_width as usize).min(cw) {
                px[(oy + ch + 1) * w + ox + xx] = color;
            }
        }
    }
    let (fw, fh) = (w * s, h * s);
    let mut rgba = Vec::with_capacity(fw * fh * 4);
    for y in 0..fh {
        for x in 0..fw {
            rgba.extend_from_slice(&px[(y / s) * w + x / s]);
        }
    }
    Ok(Image {
        width: fw as u32,
        height: fh as u32,
        rgba,
    })
}

fn widths_json(w: crate::CharWidths) -> Value {
    json!({"left": w.left, "glyph_width": w.glyph_width, "char_width": w.char_width})
}

/// Font metrics, block layout, per-glyph widths and the resolved code-to-glyph mapping.
pub fn metrics_json(font: &Font) -> Value {
    let info = font.info();
    let g = font.glyphs();
    let enc = font.encoding();
    let blocks: Vec<Value> = font
        .blocks
        .iter()
        .map(|b| match b {
            FontBlock::Info(_) => json!({"kind": "FINF"}),
            FontBlock::Glyphs(g) => json!({"kind": "CGLP", "glyphs": g.glyph_count(),
                "padding": g.padding.len()}),
            FontBlock::Widths(w) => json!({"kind": "CWDH", "index_begin": w.index_begin,
                "index_end": w.index_end, "next": w.next, "padding": w.padding.len()}),
            FontBlock::Map(m) => json!({"kind": "CMAP", "method": m.method.name(),
                "ccode_begin": m.ccode_begin, "ccode_end": m.ccode_end,
                "entries": m.pairs().len(), "next": m.next, "padding": m.padding.len()}),
            FontBlock::Other { kind, payload } => json!({
                "kind": String::from_utf8_lossy(&[kind[3], kind[2], kind[1], kind[0]]),
                "size": payload.len()}),
        })
        .collect();
    let glyphs: Vec<Value> = (0..g.glyph_count())
        .map(|i| {
            let own = font.own_widths(i as u16);
            let mut v = widths_json(own.unwrap_or(info.default_width));
            v["index"] = json!(i);
            v["default_width"] = json!(own.is_none());
            v
        })
        .collect();
    let mapping: Vec<Value> = font
        .mapping()
        .into_iter()
        .map(|(code, glyph)| {
            let ch = code_to_char(enc, code).map(|c| c.to_string());
            json!({"code": code, "char": ch, "glyph": glyph})
        })
        .collect();
    let mut out = json!({
        "format": "NFTR",
        "version": format!("{}.{}", font.version >> 8, font.version & 0xFF),
        "font_type": info.font_type,
        "encoding": enc.name(),
        "linefeed": info.linefeed,
        "alter_char_index": info.alter_char_index,
        "default_width": widths_json(info.default_width),
        "info_extension": info.extension.iter().map(|b| format!("{b:02x}")).collect::<String>(),
        "cell": {
            "width": g.cell_width, "height": g.cell_height, "size": g.cell_size,
            "baseline": g.baseline_pos, "max_char_width": g.max_char_width,
            "bpp": g.bpp, "flags": g.flags, "vertical": g.is_vertical(),
            "rotation": g.rotation_degrees(),
        },
        "glyph_count": g.glyph_count(),
        "blocks": blocks,
        "glyphs": glyphs,
        "mapping": mapping,
    });
    // Runtime-variant fields appear only when present, so documented fonts keep their
    // export unchanged.
    if g.width_prefix {
        out["cell"]["width_prefix"] = json!(true);
    }
    if let Some(l) = &font.loose {
        out["loose_framing"] = json!({"declared_file_size": l.declared_file_size,
            "size_shortfall": l.size_shortfall});
    }
    out
}

/// BDF 2.1 export (1 bit per pixel: values at or above half the maximum are set).
/// Unicode encodings and CP1252 export Unicode code points (`ISO10646-1`); Shift_JIS
/// exports the raw 16-bit code under the registry `SJIS`.
pub fn bdf(font: &Font, name: &str) -> String {
    let g = font.glyphs();
    let enc = font.encoding();
    let (ch, cw) = (g.cell_height as i32, g.cell_width as usize);
    let ascent = g.baseline_pos as i32;
    let descent = ch - ascent;
    let thresh = ((1u16 << g.bpp) / 2).max(1) as u8;
    let (registry, encoding) = match enc {
        Encoding::ShiftJis => ("SJIS", "0"),
        _ => ("ISO10646", "1"),
    };
    let mut chars = Vec::new();
    for (code, glyph) in font.mapping() {
        let point = match enc {
            Encoding::ShiftJis => Some(code as u32),
            _ => code_to_char(enc, code).map(|c| c as u32),
        };
        let Some(point) = point else { continue };
        let Some(vals) = g.glyph_pixels(glyph as usize) else {
            continue;
        };
        chars.push((code, point, font.widths_of(glyph), vals));
    }
    let mut out = String::new();
    let max_w = g.max_char_width.max(g.cell_width) as i32;
    let _ = writeln!(out, "STARTFONT 2.1");
    let _ = writeln!(out, "FONT {name}");
    let _ = writeln!(out, "SIZE {ch} 75 75");
    let _ = writeln!(out, "FONTBOUNDINGBOX {max_w} {ch} 0 {}", -descent);
    let _ = writeln!(out, "STARTPROPERTIES 4");
    let _ = writeln!(out, "FONT_ASCENT {ascent}");
    let _ = writeln!(out, "FONT_DESCENT {descent}");
    let _ = writeln!(out, "CHARSET_REGISTRY \"{registry}\"");
    let _ = writeln!(out, "CHARSET_ENCODING \"{encoding}\"");
    let _ = writeln!(out, "ENDPROPERTIES");
    let _ = writeln!(out, "CHARS {}", chars.len());
    for (code, point, w, vals) in chars {
        let gw = (w.glyph_width as usize).min(cw);
        let _ = writeln!(out, "STARTCHAR c{code:04X}");
        let _ = writeln!(out, "ENCODING {point}");
        let swidth = (w.char_width as i32 * 1000).checked_div(ch).unwrap_or(0);
        let _ = writeln!(out, "SWIDTH {swidth} 0");
        let _ = writeln!(out, "DWIDTH {} 0", w.char_width);
        let rows = if gw == 0 { 0 } else { ch };
        let _ = writeln!(out, "BBX {gw} {rows} {} {}", w.left, -descent);
        let _ = writeln!(out, "BITMAP");
        for y in 0..rows as usize {
            let mut row = vec![0u8; gw.div_ceil(8)];
            for x in 0..gw {
                if vals[y * cw + x] >= thresh {
                    row[x / 8] |= 0x80 >> (x % 8);
                }
            }
            let _ = writeln!(
                out,
                "{}",
                row.iter().map(|b| format!("{b:02X}")).collect::<String>()
            );
        }
        let _ = writeln!(out, "ENDCHAR");
    }
    let _ = writeln!(out, "ENDFONT");
    out
}
