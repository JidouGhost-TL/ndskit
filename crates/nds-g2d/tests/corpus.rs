//! Golden-corpus tests over real 2D image files (see `CONVENTIONS.md`, "Corpus tests").
//!
//! Keys, one digest each:
//!
//! - `nitro-nclr`: palettes;
//! - `nitro-ncpr`: palettes under the older `NCPR` signature;
//! - `nitro-ncgr` / `nitro-ncbr`: character data in character and bitmap layout;
//! - `nitro-nscr`: screens;
//! - `nitro-bg-render`: a screen composed with its character data and palette, named in
//!   the sample's `args` (`character`, `palette`) and read from the same key directory.
//!
//! A file is parsed strictly first and, only if that fails, with
//! [`nds_g2d::lenient_options`]; such digests carry `parse:lenient` and the variant.
//! Every digest records parsed fields, whether the file writes back byte-identically
//! and content hashes of decoded output. Skips unless `FORMATKIT_CORPUS_DIR` is set;
//! run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{corpus_root, hash_bytes, with_file_hash, Args, Digest};
use nds_g2d::{
    render_character_sheet, render_palette, render_screen, CharacterBlock, CharacterFile,
    CharacterLayout, Frame, PaletteBlock, PaletteFile, PaletteOptions, RawBlock, ScreenBlock,
    ScreenFile, SheetOptions,
};
use serde_json::{json, Value};

/// Strict parse, then the documented framing variants; `true` when only the second works.
fn parse<T>(
    bytes: &[u8],
    f: impl Fn(&[u8], &nds_g2d::ParseOptions) -> nds_g2d::Result<T>,
) -> formatkit_core::Result<(T, bool)> {
    match f(bytes, &nds_g2d::ParseOptions::strict()) {
        Ok(v) => Ok((v, false)),
        Err(strict) => f(bytes, &nds_g2d::lenient_options())
            .map(|v| (v, true))
            .map_err(|_| malformed("parse", strict)),
    }
}

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

/// A signature in reading order (files store it byte-reversed).
fn sig_name(stored: [u8; 4]) -> String {
    let [a, b, c, d] = stored;
    String::from_utf8_lossy(&[d, c, b, a]).into_owned()
}

fn u16_bytes(v: &[u16]) -> Vec<u8> {
    v.iter().flat_map(|c| c.to_le_bytes()).collect()
}

/// A fixed gray ramp, so a character sheet's pixels hash the decoded indices.
fn ramp() -> Vec<u16> {
    (0..256u16)
        .map(|i| {
            let v = (i * 31 / 255) & 31;
            v | (v << 5) | (v << 10)
        })
        .collect()
}

/// Framing fields and atoms shared by every G2D file.
fn frame_digest(f: &Frame, lenient: bool, coverage: &mut BTreeSet<String>) -> Value {
    coverage.insert(format!("version:{:#06x}", f.version));
    if lenient {
        coverage.insert("parse:lenient".into());
    }
    if f.byte_order != 0xFEFF {
        coverage.insert(format!("framing:byte-order-{:04x}", f.byte_order));
    }
    if f.missing_blocks > 0 {
        coverage.insert("framing:missing-blocks".into());
    }
    if !f.header_extension.is_empty() {
        coverage.insert("framing:header-extension".into());
    }
    if !f.slack.is_empty() {
        coverage.insert("framing:slack".into());
    }
    if !f.trailing.is_empty() {
        coverage.insert("framing:trailing".into());
    }
    if f.declared_file_size.is_some() {
        coverage.insert("framing:file-size-mismatch".into());
    }
    if f.overrun.is_some() {
        coverage.insert("framing:block-overrun".into());
    }
    let mut v = json!({
        "version": f.version,
        "header_extension": f.header_extension.len(),
        "slack": f.slack.len(),
        "trailing": f.trailing.len(),
        "declared_file_size": f.declared_file_size,
        "overrun": f.overrun.map(|o| [o.block_size, o.from_trailing]),
    });
    // Only present for the framing variants, so documented files keep their digests.
    if f.byte_order != 0xFEFF {
        v["byte_order"] = json!(f.byte_order);
    }
    if f.missing_blocks > 0 {
        v["missing_blocks"] = json!(f.missing_blocks);
    }
    v
}

fn other_block(b: &RawBlock, coverage: &mut BTreeSet<String>) -> Value {
    let name = sig_name(b.kind.as_stored());
    coverage.insert(if b.is_user_extension() {
        "block:UEXT".to_string()
    } else if b.is_name_label() {
        "block:LABL".to_string()
    } else {
        format!("block:other-{name}")
    });
    json!({ "kind": name, "len": b.payload.len(), "hash": hash_bytes(&b.payload) })
}

fn roundtrip(bytes: &[u8], out: &[u8], coverage: &mut BTreeSet<String>) -> bool {
    let ok = out == bytes;
    if !ok {
        coverage.insert("roundtrip:differs".into());
    }
    ok
}

/// `nitro-nclr` and `nitro-ncpr` (by signature).
struct PaletteSubject {
    ncpr: bool,
}

impl Digest for PaletteSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let (f, lenient) = parse(bytes, PaletteFile::parse_with)?;
        if f.is_ncpr() != self.ncpr {
            return Err(malformed("signature", "other palette signature"));
        }
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        let frame = frame_digest(&f.frame, lenient, &mut coverage);
        let p = f.palette();
        coverage.insert(format!("fmt:{:?}", p.format));
        coverage.insert(format!("extended:{}", p.is_extended()));
        if !p.gap.is_empty() {
            coverage.insert("palette:data-gap".into());
        }
        if p.fmt_upper_half() {
            coverage.insert("palette:fmt-upper-half".into());
        }
        if p.short_header {
            coverage.insert("palette:short-header".into());
        }
        if p.slot_mask().is_some() {
            coverage.insert("palette:slot-mask".into());
        }
        if p.odd_byte.is_some() {
            coverage.insert("palette:odd-byte".into());
        }
        if p.size_bytes as usize != p.colors.len() * 2 {
            coverage.insert("palette:size-field-differs".into());
        }
        if p.colors.iter().any(|c| c & 0x8000 != 0) {
            coverage.insert("palette:bit15-set".into());
        }
        let mut blocks = Vec::new();
        for b in &f.blocks {
            match b {
                PaletteBlock::Palette(_) => blocks.push(json!("PLTT")),
                PaletteBlock::Compress(_) => {
                    coverage.insert("block:PCMP".into());
                    blocks.push(json!("PCMP"));
                }
                PaletteBlock::Other(r) => blocks.push(other_block(r, &mut coverage)),
            }
        }
        let compress = f.compress_info().map(|c| {
            if !c.gap.is_empty() || !c.tail.is_empty() {
                coverage.insert("pcmp:gap-or-tail".into());
            }
            json!({
                "indices": c.indices,
                "pad": c.pad,
                "table_offset": c.table_offset,
                "gap": c.gap.len(),
                "tail": c.tail.len(),
            })
        });
        let swatch = render_palette(p, 8).map_err(|e| malformed("swatch", e))?;
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "frame": frame,
                "blocks": blocks,
                "fmt": p.format.to_u32(),
                "extended": p.extended,
                "size_bytes": p.size_bytes,
                "data_offset": p.data_offset,
                "gap": p.gap.len(),
                "colors": p.colors.len(),
                "colors_per_palette": p.colors_per_palette(),
                "palette_count": p.palette_count(),
                "odd_byte": p.odd_byte,
                "compress": compress,
                "colors_hash": hash_bytes(&u16_bytes(&p.colors)),
                "expanded_colors_hash": hash_bytes(&u16_bytes(&f.expanded_colors())),
                "swatch_rgba_hash": hash_bytes(&swatch.rgba),
            }),
            bytes,
        )
    }
}

/// `nitro-ncgr` (character layout) and `nitro-ncbr` (bitmap layout).
struct CharacterSubject {
    layout: CharacterLayout,
}

impl Digest for CharacterSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let (f, lenient) = parse(bytes, CharacterFile::parse_with)?;
        let c = f.characters();
        if c.layout() != self.layout {
            return Err(malformed("layout", "other character layout"));
        }
        let mut coverage = BTreeSet::new();
        coverage.insert(format!(
            "signature:{}",
            sig_name(f.frame.signature.as_stored())
        ));
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        let frame = frame_digest(&f.frame, lenient, &mut coverage);
        coverage.insert(format!("bpp:{:?}", c.bpp()));
        if c.is_translucent() {
            coverage.insert("char:translucent".into());
        }
        coverage.insert(format!("pixel-fmt:{:?}", c.pixel_format));
        coverage.insert(format!("mapping:{:?}", c.mapping));
        coverage.insert(format!("vram-transfer:{}", c.is_vram_transfer()));
        coverage.insert(format!(
            "size:{}",
            if c.size_in_chars().is_some() {
                "2d"
            } else {
                "unsized"
            }
        ));
        if c.is_compressed_set() {
            coverage.insert("char:compressed-set".into());
        }
        if c.sheet_exceeds_data() {
            coverage.insert("char:sheet-exceeds-data".into());
        }
        if !c.gap.is_empty() {
            coverage.insert("char:data-gap".into());
        }
        if !c.tail.is_empty() {
            coverage.insert("char:tail".into());
        }
        if c.size_bytes as usize != c.data.len() {
            coverage.insert("char:size-field-differs".into());
        }
        let mut blocks = Vec::new();
        for b in &f.blocks {
            match b {
                CharacterBlock::Character(_) => blocks.push(json!("CHAR")),
                CharacterBlock::Position(p, rest) => {
                    coverage.insert("block:CPOS".into());
                    blocks.push(json!({
                        "kind": "CPOS",
                        "src": [p.src_x, p.src_y, p.src_w, p.src_h],
                        "rest": rest.len(),
                    }));
                }
                CharacterBlock::Other(r) => blocks.push(other_block(r, &mut coverage)),
            }
        }
        let sheet = match render_character_sheet(c, &ramp(), SheetOptions::default()) {
            Ok(r) => json!({
                "width": r.image.width,
                "height": r.image.height,
                "rgba_hash": hash_bytes(&r.image.rgba),
            }),
            Err(_) => {
                coverage.insert("sheet:unrendered".into());
                Value::Null
            }
        };
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "frame": frame,
                "blocks": blocks,
                "height": c.height,
                "width": c.width,
                "pixel_fmt": c.pixel_format.to_u32(),
                "mapping": c.mapping.to_u32(),
                "character_format": c.character_format,
                "size_bytes": c.size_bytes,
                "data_offset": c.data_offset,
                "gap": c.gap.len(),
                "tail": c.tail.len(),
                "char_count": c.char_count(),
                "data_hash": hash_bytes(&c.data),
                "sheet": sheet,
            }),
            bytes,
        )
    }
}

fn screen_digest(f: &ScreenFile, coverage: &mut BTreeSet<String>) -> Value {
    let s = f.screen();
    coverage.insert(format!("screen-format:{:?}", s.format));
    coverage.insert(format!("color-mode:{:?}", s.color_mode));
    coverage.insert(format!("layout:{:?}", s.layout()));
    if !s.tail.is_empty() {
        coverage.insert("screen:tail".into());
    }
    if s.data.len() != s.expected_units() * s.unit_bytes() {
        coverage.insert("screen:size-differs".into());
    }
    let mut blocks = Vec::new();
    for b in &f.blocks {
        match b {
            ScreenBlock::Screen(_) => blocks.push(json!("SCRN")),
            ScreenBlock::Other(r) => blocks.push(other_block(r, coverage)),
        }
    }
    let entries = s.entries();
    if s.format.is_character_based() {
        if entries.iter().any(|e| e.h_flip || e.v_flip) {
            coverage.insert("entries:flipped".into());
        }
        let palettes: BTreeSet<u8> = entries.iter().map(|e| e.palette).collect();
        if palettes.len() > 1 {
            coverage.insert("entries:multi-palette".into());
        }
    }
    let raw: Vec<u16> = entries.iter().map(|e| e.to_u16()).collect();
    json!({
        "blocks": blocks,
        "width": s.width,
        "height": s.height,
        "color_mode": s.color_mode.to_u16(),
        "format": s.format.to_u16(),
        "data": s.data.len(),
        "tail": s.tail.len(),
        "expected_units": s.expected_units(),
        "entries": entries.len(),
        "max_char_name": entries.iter().map(|e| e.char_name).max(),
        "entries_hash": hash_bytes(&u16_bytes(&raw)),
    })
}

/// `nitro-nscr`.
struct ScreenSubject;

impl Digest for ScreenSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let (f, lenient) = parse(bytes, ScreenFile::parse_with)?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        let frame = frame_digest(&f.frame, lenient, &mut coverage);
        let screen = screen_digest(&f, &mut coverage);
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "frame": frame,
                "screen": screen,
            }),
            bytes,
        )
    }
}

const BG_RENDER: &str = "nitro-bg-render";

fn sidecar(key: &str, args: &Args, role: &str) -> formatkit_core::Result<Vec<u8>> {
    let name = args
        .str(role)
        .ok_or_else(|| malformed("args", format!("missing {role} sidecar")))?;
    let path = corpus_root(&format!("{key} {role} sidecar"))
        .ok_or_else(|| malformed("corpus", "no corpus configured"))?
        .join(key)
        .join(name);
    std::fs::read(&path).map_err(|e| malformed(role, e))
}

/// `nitro-bg-render`: the screen composed from its character data and palette.
struct BgRenderSubject;

impl Digest for BgRenderSubject {
    fn digest(&self, bytes: &[u8], args: &Args) -> formatkit_core::Result<Value> {
        let screen = ScreenFile::parse(bytes).map_err(|e| malformed("screen", e))?;
        let chars = CharacterFile::parse(&sidecar(BG_RENDER, args, "character")?)
            .map_err(|e| malformed("character", e))?;
        let palette = PaletteFile::parse(&sidecar(BG_RENDER, args, "palette")?)
            .map_err(|e| malformed("palette", e))?;
        let s = screen.screen();
        let c = chars.characters();
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("screen-format:{:?}", s.format));
        coverage.insert(format!("color-mode:{:?}", s.color_mode));
        coverage.insert(format!("bpp:{:?}", c.bpp()));
        coverage.insert(format!("char-layout:{:?}", c.layout()));
        coverage.insert(format!("extended:{}", palette.palette().is_extended()));
        if palette.compress_info().is_some() {
            coverage.insert("palette:PCMP".into());
        }
        let r = render_screen(
            s,
            Some(c),
            &palette.expanded_colors(),
            PaletteOptions::default(),
        )
        .map_err(|e| malformed("render", e))?;
        if r.missing_chars > 0 {
            coverage.insert("render:missing-chars".into());
        }
        if r.missing_colors > 0 {
            coverage.insert("render:missing-colors".into());
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "width": r.image.width,
                "height": r.image.height,
                "missing_chars": r.missing_chars,
                "missing_colors": r.missing_colors,
                "rgba_hash": hash_bytes(&r.image.rgba),
            }),
            bytes,
        )
    }
}

#[test]
fn nitro_nclr_matches_spec() {
    formatkit_corpus_test::run_dir("nitro-nclr", &PaletteSubject { ncpr: false });
}

#[test]
fn nitro_ncpr_matches_spec() {
    formatkit_corpus_test::run_dir("nitro-ncpr", &PaletteSubject { ncpr: true });
}

#[test]
fn nitro_ncgr_matches_spec() {
    formatkit_corpus_test::run_dir(
        "nitro-ncgr",
        &CharacterSubject {
            layout: CharacterLayout::Character,
        },
    );
}

#[test]
fn nitro_ncbr_matches_spec() {
    formatkit_corpus_test::run_dir(
        "nitro-ncbr",
        &CharacterSubject {
            layout: CharacterLayout::Bitmap,
        },
    );
}

#[test]
fn nitro_nscr_matches_spec() {
    formatkit_corpus_test::run_dir("nitro-nscr", &ScreenSubject);
}

#[test]
fn nitro_bg_render_matches_spec() {
    formatkit_corpus_test::run_dir(BG_RENDER, &BgRenderSubject);
}
