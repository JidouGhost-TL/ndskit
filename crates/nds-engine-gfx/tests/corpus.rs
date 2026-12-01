//! Golden-corpus tests over engine image and data files and GIF (see `CONVENTIONS.md`,
//! "Corpus tests").
//!
//! One key per format: `gif`, `engine-nimg`, `engine-rgca`, `engine-ntex`, `engine-ftex`,
//! `engine-vchr`, `engine-vpal`, `engine-vscr`, `engine-grph`, `engine-bldt` (the body
//! kind comes from `args.ext`, the extension the file shipped with), `engine-piff`,
//! `engine-ngr1`, `engine-fnt1`, `engine-collision-mesh`, `engine-dst1`, `engine-nfid`, `engine-pscr`, `engine-flap`
//! and `engine-nametex`.
//! Each digest records the parsed fields, whether the file writes back byte-identically
//! and hashes of the decoded output. Images that need a partner file are drawn with a
//! grey ramp here.
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use nds_engine_gfx::bldt::{Bldt, Body, Kind};
use nds_engine_gfx::colmesh::CollisionMesh;
use nds_engine_gfx::ftex::Ftex;
use nds_engine_gfx::gif::{Gif, GifBlock};
use nds_engine_gfx::grph::{Grph, Pixels as GrphPixels};
use nds_engine_gfx::nametex::NameTexture;
use nds_engine_gfx::nimg::{Nimg, Pixels};
use nds_engine_gfx::ntex::Ntex;
use nds_engine_gfx::piff::{Chunk, Piff};
use nds_engine_gfx::rgca::Rgca;
use nds_engine_gfx::texel::gx_name;
use nds_engine_gfx::vchr::{Vchr, Vpal, Vscr};
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn roundtrip(bytes: &[u8], out: &[u8], coverage: &mut BTreeSet<String>) -> bool {
    let ok = out == bytes;
    if !ok {
        coverage.insert("roundtrip:differs".into());
    }
    ok
}

struct GifSubject;

impl Digest for GifSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let g = Gif::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &g.to_bytes(), &mut coverage);
        coverage.insert(format!("version:{}", String::from_utf8_lossy(&g.version)));
        if g.global_colors.is_some() {
            coverage.insert("color-table:global".into());
        }
        for b in &g.blocks {
            match b {
                GifBlock::Extension { label, .. } => {
                    coverage.insert(format!("extension:{label:#04x}"));
                }
                GifBlock::Image(im) => {
                    coverage.insert(format!("lzw-min-code-size:{}", im.min_code_size));
                    if im.local_colors.is_some() {
                        coverage.insert("color-table:local".into());
                    }
                    if im.interlaced() {
                        coverage.insert("interlaced".into());
                    }
                }
            }
        }
        if !g.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        let frames = g.frames().map_err(|e| malformed("decode", e))?;
        coverage.insert(format!(
            "frames:{}",
            if frames.len() > 1 { "many" } else { "one" }
        ));
        let decoded: Vec<Value> = frames
            .iter()
            .map(|f| json!({"delay": f.delay, "rgba_hash": hash_bytes(&f.image.rgba)}))
            .collect();
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "width": g.width,
                "height": g.height,
                "blocks": g.blocks.len(),
                "trailing": g.trailing.len(),
                "frames": decoded,
            }),
            bytes,
        )
    }
}

struct NimgSubject;

impl Digest for NimgSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let f = Nimg::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        coverage.insert(format!("pixel-type:{}", f.pixel_type.name()));
        coverage.insert(
            match f.pixels {
                Pixels::Raw(_) => "chunk:IPXL",
                Pixels::Compressed(_) => "chunk:CPXL",
            }
            .into(),
        );
        if f.size_is_decoded() {
            coverage.insert("size-field:uncompressed".into());
        }
        let img = f.to_image().map_err(|e| malformed("decode", e))?;
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "size_field": f.size,
                "pixel_type": f.pixel_type.code(),
                "width": f.width,
                "height": f.height,
                "rgba_hash": hash_bytes(&img.rgba),
            }),
            bytes,
        )
    }
}

struct RgcaSubject;

impl Digest for RgcaSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let mut coverage = BTreeSet::new();
        let f = match Rgca::parse(bytes) {
            Ok(f) => f,
            Err(e) => {
                coverage.insert("variant:cut".into());
                Rgca::parse_lenient(bytes).map_err(|_| malformed("parse", e))?
            }
        };
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        coverage.insert(format!("version:{:#06x}", f.version));
        coverage.insert(format!("pixel-format:{}", f.pixel_format));
        coverage.insert(format!("mapping:{:#x}", f.mapping));
        if f.mapping != 0 {
            let nominal = f.width as u64 * f.height as u64 * f.bpp().char_bytes() as u64;
            coverage.insert(format!(
                "1d-shape:{}",
                match nominal.cmp(&(f.size_bytes as u64)) {
                    std::cmp::Ordering::Equal => "fills",
                    std::cmp::Ordering::Greater => "exceeds",
                    std::cmp::Ordering::Less => "short",
                }
            ));
        }
        if !f.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        let chars = f.characters();
        let gray: Vec<u16> = (0..256u16).map(|i| (i >> 3) * 0x421).collect();
        let sheet = nds_g2d::render_character_sheet(&chars, &gray, Default::default())
            .map_err(|e| malformed("render", e))?;
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "file_size": f.file_size,
                "width": f.width,
                "height": f.height,
                "size_bytes": f.size_bytes,
                "data_len": f.data.len(),
                "trailing": f.trailing.len(),
                "chars": chars.char_count(),
                "sheet_rgba_hash": hash_bytes(&sheet.image.rgba),
            }),
            bytes,
        )
    }
}

#[test]
fn gif_matches_spec() {
    formatkit_corpus_test::run_dir("gif", &GifSubject);
}

#[test]
fn engine_nimg_matches_spec() {
    formatkit_corpus_test::run_dir("engine-nimg", &NimgSubject);
}

#[test]
fn engine_rgca_matches_spec() {
    formatkit_corpus_test::run_dir("engine-rgca", &RgcaSubject);
}

fn img_hash(img: &formatkit_core::Image) -> Value {
    json!({"width": img.width, "height": img.height, "rgba_hash": hash_bytes(&img.rgba)})
}

struct NameTexSubject;

impl Digest for NameTexSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let t = NameTexture::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let out = t.to_bytes().map_err(|e| malformed("write", e))?;
        let roundtrip_ok = roundtrip(bytes, &out, &mut coverage);
        coverage.insert(format!("gx-format:{}", t.format_name()));
        if t.name_field[t.name().len() + 1..]
            .iter()
            .any(|&b| b != 0xCC)
        {
            coverage.insert("name-fill:other".into());
        }
        if t.runtime != [0xCC; 8] {
            coverage.insert("runtime:set".into());
        }
        if t.gx_format == nds_engine_gfx::nametex::DIRECT {
            coverage.insert("palette:none".into());
        }
        let img = t.to_image().map_err(|e| malformed("image", e))?;
        with_file_hash(
            json!({"coverage": coverage, "roundtrip": roundtrip_ok,
                   "name": String::from_utf8_lossy(t.name()),
                   "fields": {"gx_format": t.gx_format, "size": [t.width, t.height],
                              "source_size": [t.source_width, t.source_height],
                              "size_codes": [t.s_size, t.t_size], "param": t.param,
                              "field50": t.field50, "palette_bytes": t.palette_bytes},
                   "rgba": hash_bytes(&img.rgba)}),
            bytes,
        )
    }
}

struct NtexSubject;

impl Digest for NtexSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let f = Ntex::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        coverage.insert(format!("layout:{}", f.layout_name()));
        coverage.insert(format!("gx-format:{}", gx_name(f.gx_format())));
        let mut fields = json!({});
        match &f {
            Ntex::Header32(h) => {
                coverage.insert(format!("kind:{}", h.kind));
                if h.palettes > 1 {
                    coverage.insert("multi-palette".into());
                }
                if !h.trailing.is_empty() {
                    coverage.insert("framing:trailing".into());
                }
                if h.kind >= 2 && h.height % 8 != 0 {
                    coverage.insert("chars:partial-row".into());
                }
                fields = json!({"size": [h.width, h.height], "colors": h.colors, "palettes": h.palettes,
                                "flag": h.flag, "size2": [h.width2, h.height2], "kind": h.kind,
                                "extra": h.extra, "trailing": h.trailing.len()});
            }
            Ntex::Pow2(p) => {
                if p.field24 != 0 {
                    coverage.insert("pow2:field24".into());
                }
                if p.texels.len() as u64
                    > ((8u64 << p.s_log)
                        * p.height as u64
                        * nds_engine_gfx::texel::gx_bits(p.gx_format as u8).unwrap() as u64
                        / 8)
                {
                    coverage.insert("pow2:full-t-rows".into());
                }
                fields = json!({"size": [p.width, p.height], "log": [p.s_log, p.t_log], "flag": p.flag,
                                "field24": p.field24});
            }
            Ntex::Compact(c) => {
                fields = json!({"log": [c.s_log, c.t_log], "palette_bytes": c.palette.len()});
            }
        }
        let image = f.to_image().map_err(|e| malformed("decode", e))?;
        with_file_hash(
            json!({"coverage": coverage, "roundtrip_ok": roundtrip_ok, "fields": fields,
                   "colors_hash": hash_bytes(&f.colors().iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<_>>()),
                   "image": image.as_ref().map(img_hash)}),
            bytes,
        )
    }
}

struct FtexSubject;

impl Digest for FtexSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let f = Ftex::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        let decoded = match &f {
            Ftex::Texture(t) => {
                coverage.insert(format!("codec:{:?}", t.codec()).to_lowercase());
                coverage.insert(format!("gx-format:{}", gx_name(t.format)));
                coverage.insert(
                    if t.has_palette() {
                        "palette:embedded"
                    } else {
                        "palette:external"
                    }
                    .into(),
                );
                if t.texels_padded() {
                    coverage.insert("texels:padded".into());
                }
                let b = t.body().map_err(|e| malformed("body", e))?;
                if b.stream_short {
                    coverage.insert("lz77:stream-short".into());
                }
                if b.reference_before_start {
                    coverage.insert("lz77:reference-before-start".into());
                }
                let img = t.to_image(None).map_err(|e| malformed("decode", e))?;
                json!({"size": [t.width, t.height], "tex_size": t.tex_size, "pal_size": t.pal_size,
                       "flags": t.flags, "body_hash": hash_bytes(&[b.palette, b.texels].concat()),
                       "images": [img_hash(&img)]})
            }
            Ftex::Archive(a) => {
                coverage.insert("variant:archive".into());
                let imgs = a.images().map_err(|e| malformed("decode", e))?;
                json!({"members": a.members.len(), "images": imgs.iter().map(img_hash).collect::<Vec<_>>()})
            }
        };
        with_file_hash(
            json!({"coverage": coverage, "roundtrip_ok": roundtrip_ok, "decoded": decoded}),
            bytes,
        )
    }
}

/// `engine-vchr`, `engine-vpal`, `engine-vscr`.
struct VSubject(&'static str);

impl Digest for VSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let mut coverage = BTreeSet::new();
        let (roundtrip_ok, fields) = match self.0 {
            "VCHR" => {
                let f = Vchr::parse(bytes).map_err(|e| malformed("parse", e))?;
                coverage.insert(format!("bpp:{}", f.bpp()));
                coverage.insert(
                    if f.palette_path.is_empty() {
                        "palette-path:none"
                    } else {
                        "palette-path"
                    }
                    .into(),
                );
                (
                    roundtrip(bytes, &f.to_bytes(), &mut coverage),
                    json!({"size": [f.width, f.height], "mode": f.mode,
                        "palette_path": String::from_utf8_lossy(&f.palette_path), "sheet": img_hash(&f.sheet(None))}),
                )
            }
            "VPAL" => {
                let f = Vpal::parse(bytes).map_err(|e| malformed("parse", e))?;
                coverage.insert(format!(
                    "shape:{}x{}",
                    f.colors_per_palette,
                    f.palettes.min(2)
                ));
                (
                    roundtrip(bytes, &f.to_bytes(), &mut coverage),
                    json!({"colors_per_palette": f.colors_per_palette, "palettes": f.palettes,
                        "colors_hash": hash_bytes(&f.colors.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<_>>())}),
                )
            }
            _ => {
                let f = Vscr::parse(bytes).map_err(|e| malformed("parse", e))?;
                coverage.insert(
                    if f.chars_path.is_empty() {
                        "characters-path:none"
                    } else {
                        "characters-path"
                    }
                    .into(),
                );
                (
                    roundtrip(bytes, &f.to_bytes(), &mut coverage),
                    json!({"size": [f.width, f.height], "reserved": f.reserved,
                        "characters_path": String::from_utf8_lossy(&f.chars_path),
                        "entries_hash": hash_bytes(&f.entries.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<_>>())}),
                )
            }
        };
        with_file_hash(
            json!({"coverage": coverage, "roundtrip_ok": roundtrip_ok, "fields": fields}),
            bytes,
        )
    }
}

struct GrphSubject;

impl Digest for GrphSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let f = Grph::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        if f.slack > 0 {
            coverage.insert("framing:slack".into());
        }
        if f.animations().is_some() {
            coverage.insert("block:GANM".into());
        }
        let pal = f
            .palette()
            .ok_or_else(|| malformed("parse", "no palette block"))?;
        if pal.slot != 0 {
            coverage.insert("gpal:slot".into());
        }
        if pal.colors.is_empty() {
            coverage.insert("gpal:empty".into());
        }
        let mut images = Vec::new();
        for g in f.images() {
            coverage.insert(format!(
                "gimg:format-{:#x}{}",
                g.format,
                if g.is_compressed() { ":rl" } else { "" }
            ));
            if let GrphPixels::Composite { images: subs, .. } = &g.pixels {
                for s in subs {
                    coverage.insert(format!(
                        "piece:format-{:#x}{}",
                        s.format,
                        if s.is_compressed() { ":rl" } else { "" }
                    ));
                }
            }
            let (img, missing) = g.render(pal).map_err(|e| malformed("render", e))?;
            if missing > 0 {
                coverage.insert("render:outside-palette".into());
            }
            images.push(json!({"image": img_hash(&img), "missing": missing}));
        }
        let anims = f.animations().map(|a| a.anims.len());
        with_file_hash(
            json!({"coverage": coverage, "roundtrip_ok": roundtrip_ok, "blocks": f.blocks.len(),
                   "slack": f.slack, "palette": [pal.colors_per_palette, pal.palettes, pal.first_index, pal.slot],
                   "animations": anims, "images": images}),
            bytes,
        )
    }
}

struct BldtSubject;

impl Digest for BldtSubject {
    fn digest(&self, bytes: &[u8], args: &Args) -> formatkit_core::Result<Value> {
        let ext = args
            .str("ext")
            .ok_or_else(|| malformed("args", "missing ext"))?;
        let kind = Kind::from_ext(ext);
        let f = Bldt::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        coverage.insert(format!("kind:{}", kind.name()));
        coverage.insert(
            if f.stream.is_some() {
                "codec:lz77"
            } else {
                "codec:none"
            }
            .into(),
        );
        if f.stream.as_ref().is_some_and(|s| s.last() == Some(&0)) {
            coverage.insert("lz77:zero-tail".into());
        }
        let (inner, nested) = f.inner().map_err(|e| malformed("inner", e))?;
        if nested {
            coverage.insert("nested".into());
        }
        let body = Body::parse(kind, &inner).map_err(|e| malformed("body", e))?;
        roundtrip(&inner, &body.to_bytes(), &mut coverage);
        let decoded = match &body {
            Body::Palette(p) => json!({"colors": p.colors.len()}),
            Body::Screen(s) => {
                if !s.extra.is_empty() {
                    coverage.insert("screen:extra".into());
                }
                json!({"size": [s.width, s.height], "extra": s.extra.len()})
            }
            Body::Characters(c) => {
                coverage.insert(format!("mode:{}", c.mode));
                let sheet = (c.mode < 4).then(|| img_hash(&c.sheet(None)));
                json!({"sheet": [c.sheet_w, c.sheet_h], "aux": c.aux, "bytes": c.data.len(), "image": sheet})
            }
            Body::Sprites(sp) => {
                if !sp.transforms.is_empty() {
                    coverage.insert("sprites:transforms".into());
                }
                if !sp.affine.is_empty() {
                    coverage.insert("sprites:affine".into());
                }
                if sp.frames_past_cells() > 0 {
                    coverage.insert("sprites:frame-past-cells".into());
                }
                json!({"animations": sp.animations.len(), "frames": sp.frames.len(), "cells": sp.cells.len(),
                       "entries": sp.entries.len()})
            }
            Body::PaletteAnimation(p) => json!({"tracks": p.tracks.len(),
                "keys": p.tracks.iter().map(|t| t.keys.len()).sum::<usize>()}),
            Body::Other(b) => json!({"bytes": b.len()}),
        };
        with_file_hash(
            json!({"coverage": coverage, "roundtrip_ok": roundtrip_ok, "word": f.word,
                   "body_hash": hash_bytes(&inner), "decoded": decoded}),
            bytes,
        )
    }
}

struct PiffSubject;

impl Digest for PiffSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let f = Piff::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        let mut chunks = Vec::new();
        for c in &f.chunks {
            let k = match c {
                Chunk::Sections(_) => "RBHH".to_string(),
                Chunk::Body(_) => "BODY".into(),
                Chunk::Packed { unit, pad, .. } => {
                    if !pad.is_empty() {
                        coverage.insert("packed:padding".into());
                    }
                    format!("packed:{unit}")
                }
                Chunk::Relocations { .. } => "RELC".into(),
                Chunk::Globals { seed, .. } => {
                    coverage.insert(format!("glob-seed:{seed}"));
                    "GLOB".into()
                }
            };
            coverage.insert(format!("chunk:{k}"));
            chunks.push(k);
        }
        for s in f.sections() {
            coverage.insert(format!("heap:{}", s.heap));
            coverage.insert(format!(
                "address:{}",
                match s.address {
                    0 => "allocate",
                    1..=0xFFF => "slot",
                    _ => "fixed",
                }
            ));
        }
        let bodies = f.chunks.iter().filter_map(|c| match c {
            Chunk::Body(b) => Some(Some(b.len())),
            Chunk::Packed { .. } => Some(None),
            _ => None,
        });
        if bodies
            .zip(f.sections())
            .any(|(n, s)| n.is_some_and(|n| n < s.size as usize))
        {
            coverage.insert("section:body-shorter".into());
        }
        let l = f.load().map_err(|e| malformed("load", e))?;
        let textures = l.textures().map_err(|e| malformed("textures", e))?;
        let mut tex = Vec::new();
        for t in &textures {
            coverage.insert(format!("texture:{}", gx_name(t.format)));
            tex.push(json!({"name": t.name, "image": img_hash(&t.to_image().map_err(|e| malformed("texture", e))?)}));
        }
        let frames = match l.sprite_frames() {
            Some(r) => {
                coverage.insert("sprites".into());
                let fr = r.map_err(|e| malformed("sprites", e))?;
                Some(
                    fr.iter()
                        .map(|f| f.as_ref().map(img_hash))
                        .collect::<Vec<_>>(),
                )
            }
            None => None,
        };
        with_file_hash(
            json!({"coverage": coverage, "roundtrip_ok": roundtrip_ok, "chunks": chunks,
                   "sections_hash": hash_bytes(&l.sections.concat()), "symbols": l.symbols.len(),
                   "textures": tex, "frames": frames}),
            bytes,
        )
    }
}

#[test]
fn engine_nametex_matches_spec() {
    formatkit_corpus_test::run_dir("engine-nametex", &NameTexSubject);
}

#[test]
fn engine_ntex_matches_spec() {
    formatkit_corpus_test::run_dir("engine-ntex", &NtexSubject);
}

#[test]
fn engine_ftex_matches_spec() {
    formatkit_corpus_test::run_dir("engine-ftex", &FtexSubject);
}

#[test]
fn engine_vchr_matches_spec() {
    formatkit_corpus_test::run_dir("engine-vchr", &VSubject("VCHR"));
}

#[test]
fn engine_vpal_matches_spec() {
    formatkit_corpus_test::run_dir("engine-vpal", &VSubject("VPAL"));
}

#[test]
fn engine_vscr_matches_spec() {
    formatkit_corpus_test::run_dir("engine-vscr", &VSubject("VSCR"));
}

#[test]
fn engine_grph_matches_spec() {
    formatkit_corpus_test::run_dir("engine-grph", &GrphSubject);
}

#[test]
fn engine_bldt_matches_spec() {
    formatkit_corpus_test::run_dir("engine-bldt", &BldtSubject);
}

#[test]
fn engine_piff_matches_spec() {
    formatkit_corpus_test::run_dir("engine-piff", &PiffSubject);
}

/// `engine-ngr1`: one `NGR1` graphic per sample: canvas, mode, section sizes, frame
/// count, byte-identical write and the rendered pixels (modes 1 and 2).
struct Ngr1Subject;

impl Digest for Ngr1Subject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_gfx::ngr1::Ngr1;
        let f = Ngr1::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        coverage.insert(format!("mode:{}", f.mode()));
        coverage.insert(
            if f.map.is_empty() {
                "map:none"
            } else {
                "map:screen"
            }
            .into(),
        );
        if !f.gap.is_empty() {
            coverage.insert(format!("gap:{}", f.gap.len()));
        }
        coverage.insert(format!("frames:{}", f.frame_count().min(2)));
        let img = f.to_image();
        if img.is_some() {
            coverage.insert("rendered".into());
        }
        with_file_hash(
            json!({
                "coverage": coverage, "roundtrip_ok": roundtrip_ok,
                "width": f.width, "height": f.height, "mode": f.mode(),
                "chars": f.chars.len(), "map": f.map.len(), "colors": f.colors(),
                "frames": f.frame_count(), "frames_hash": hash_bytes(&f.frames),
                "image": img.as_ref().map(img_hash),
            }),
            bytes,
        )
    }
}

#[test]
fn engine_ngr1_matches_spec() {
    formatkit_corpus_test::run_dir("engine-ngr1", &Ngr1Subject);
}

/// `engine-fnt1`: one `FNT1` font per sample: strip size, glyph count, a hash of the
/// glyph metrics, palette size, byte-identical write and the rendered strip.
struct Fnt1Subject;

impl Digest for Fnt1Subject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_gfx::fnt1::Fnt1;
        let f = Fnt1::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        coverage.insert(format!("colors:{}", f.colors()));
        coverage.insert(format!("height:{}", f.height()));
        if f.glyphs.iter().any(|g| g.code > 0x7F) {
            coverage.insert("codes:utf-8".into());
        }
        let metrics: Vec<u8> = f
            .glyphs
            .iter()
            .flat_map(|g| {
                let mut v = g.code.to_le_bytes().to_vec();
                v.extend(g.x.to_le_bytes());
                v.extend(g.bytes);
                v
            })
            .collect();
        let img = f.to_image();
        with_file_hash(
            json!({
                "coverage": coverage, "roundtrip_ok": roundtrip_ok,
                "width": f.width, "height": f.height(), "glyphs": f.glyphs.len(),
                "metrics_hash": hash_bytes(&metrics), "colors": f.colors(),
                "image": img_hash(&img),
            }),
            bytes,
        )
    }
}

#[test]
fn engine_fnt1_matches_spec() {
    formatkit_corpus_test::run_dir("engine-fnt1", &Fnt1Subject);
}

struct CollisionMeshSubject;

impl Digest for CollisionMeshSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let m = CollisionMesh::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &m.to_bytes(), &mut coverage);
        coverage.insert(format!("attribute:{:#x}", m.attribute));
        coverage.insert(
            if m.triangles.len() > 64 {
                "triangles:many"
            } else {
                "triangles:few"
            }
            .into(),
        );
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        for v in m.triangles.iter().flatten() {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "attribute": m.attribute,
                "triangles": m.triangles.len(),
                "bounds": [lo, hi],
                "obj_hash": hash_bytes(m.to_obj().as_bytes()),
            }),
            bytes,
        )
    }
}

#[test]
fn engine_collision_mesh_matches_spec() {
    formatkit_corpus_test::run_dir("engine-collision-mesh", &CollisionMeshSubject);
}

/// `engine-dst1`: one `DST1` texture per sample: format, canvas, palette size,
/// byte-identical write and the rendered pixels.
struct Dst1Subject;

impl Digest for Dst1Subject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_gfx::dst1::Dst1;
        let f = Dst1::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let written = f.to_bytes().map_err(|e| malformed("write", e))?;
        let roundtrip_ok = roundtrip(bytes, &written, &mut coverage);
        coverage.insert(format!("format:{}", gx_name(f.format as u8)));
        coverage.insert(format!("flags:{}", f.flags));
        if f.layout != nds_engine_gfx::dst1::Layout::Flags {
            coverage.insert(format!("layout:{:?}", f.layout).to_lowercase());
        }
        let img = f.to_image().map_err(|e| malformed("render", e))?;
        with_file_hash(
            json!({
                "coverage": coverage, "roundtrip_ok": roundtrip_ok, "format": f.format,
                "width": f.width, "height": f.height, "colors": f.colors(),
                "tail": f.tail.len(), "image": img_hash(&img),
            }),
            bytes,
        )
    }
}

#[test]
fn engine_dst1_matches_spec() {
    formatkit_corpus_test::run_dir("engine-dst1", &Dst1Subject);
}

/// `engine-nfid`: one `NFID` glyph-metrics file per sample: glyph count, metric, a hash
/// of the records, the description and byte-identical write.
struct NfidSubject;

impl Digest for NfidSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_gfx::nfid::Nfid;
        let f = Nfid::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        let desc = f.description();
        coverage.insert(
            match (&desc, f.tail.is_empty()) {
                (Some(_), _) => "tail:fdsc",
                (None, true) => "tail:none",
                (None, false) => "tail:other",
            }
            .into(),
        );
        if f.size_words[0] == 0xDEAD_BEEF {
            coverage.insert("sizes:placeholder".into());
        }
        let recs: Vec<u8> = f
            .glyphs
            .iter()
            .flat_map(|g| {
                g.code
                    .to_le_bytes()
                    .into_iter()
                    .chain(g.values.iter().flat_map(|v| v.to_le_bytes()))
            })
            .collect();
        with_file_hash(
            json!({
                "coverage": coverage, "roundtrip_ok": roundtrip_ok, "glyphs": f.glyphs.len(),
                "metric": f.metric, "records_hash": hash_bytes(&recs), "description": desc,
            }),
            bytes,
        )
    }
}

#[test]
fn engine_nfid_matches_spec() {
    formatkit_corpus_test::run_dir("engine-nfid", &NfidSubject);
}

/// `engine-pscr` / `engine-flap`: one `RCSP` or `FLAP` file per sample: canvas, mode or
/// stored value, pad length, byte-identical write and the drawn pixels.
struct PscrSubject;

impl Digest for PscrSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        use nds_engine_gfx::pscr::{Flap, Rcsp};
        let mut coverage = BTreeSet::new();
        let v = if bytes.starts_with(b"RCSP") {
            let f = Rcsp::parse(bytes).map_err(|e| malformed("parse", e))?;
            let w = f.to_bytes().map_err(|e| malformed("write", e))?;
            let ok = roundtrip(bytes, &w, &mut coverage);
            coverage.insert(format!("mode:{}", f.mode));
            coverage.insert(format!("pad:{}", f.pad.len()));
            json!({"width": f.width, "height": f.height, "mode": f.mode, "aux": f.aux,
                   "pad": f.pad.len(), "roundtrip_ok": ok, "image": img_hash(&f.to_image())})
        } else {
            let f = Flap::parse(bytes).map_err(|e| malformed("parse", e))?;
            let w = f.to_bytes().map_err(|e| malformed("write", e))?;
            let ok = roundtrip(bytes, &w, &mut coverage);
            let n = u32::from(f.width) * u32::from(f.height);
            coverage.insert(
                if f.value == n {
                    "value:pixels"
                } else if f.value == 2 * n {
                    "value:2x"
                } else {
                    "value:other"
                }
                .into(),
            );
            coverage.insert(format!("pad:{}", f.pad.len()));
            json!({"width": f.width, "height": f.height, "value": f.value, "pad": f.pad.len(),
                   "roundtrip_ok": ok, "image": img_hash(&f.to_image())})
        };
        let mut v = v;
        v["coverage"] = json!(coverage);
        with_file_hash(v, bytes)
    }
}

#[test]
fn engine_pscr_matches_spec() {
    formatkit_corpus_test::run_dir("engine-pscr", &PscrSubject);
}

#[test]
fn engine_flap_matches_spec() {
    formatkit_corpus_test::run_dir("engine-flap", &PscrSubject);
}
