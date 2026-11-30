//! Golden-corpus tests over real cell, animation and multi-cell files (see
//! `CONVENTIONS.md`, "Corpus tests").
//!
//! Keys, one digest each: `nitro-ncer`, `nitro-nanr`, `nitro-nmar`, `nitro-nmcr`, and
//! `nitro-cell-render` (every cell of an NCER drawn with the character data and palette
//! named in the sample's `args`, read from the same key directory).
//!
//! A file is parsed strictly first and, only if that fails, with
//! [`nds_g2d_cell::lenient_options`] (lenient block sizes, the zero byte-order mark,
//! absent trailing blocks);
//! the digest records which path succeeded. Digests record parsed fields, whether the
//! file writes back byte-identically, whether the canonical `relayout` reproduces it,
//! and content hashes of the decoded records and the JSON export. Skips unless
//! `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{corpus_root, hash_bytes, with_file_hash, Args, Digest};
use nds_g2d_cell::render::{render_cell, Graphics};
use nds_g2d_cell::{
    json, AnimBank, Bank, CellBank, FileBlock, FrameContent, G2dFile, LabelBlock, MultiCellBank,
    ObjEffect, ParseOptions, UserExBlock,
};
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

/// Strict parse, then the documented framing variants; `true` when only the lenient parse
/// succeeds.
fn parse<T>(
    bytes: &[u8],
    f: impl Fn(&[u8], &ParseOptions) -> nds_g2d_cell::Result<T>,
) -> formatkit_core::Result<(T, bool)> {
    match f(bytes, &ParseOptions::strict()) {
        Ok(v) => Ok((v, false)),
        Err(strict) => f(bytes, &nds_g2d_cell::lenient_options())
            .map(|v| (v, true))
            .map_err(|_| malformed("parse", strict)),
    }
}

/// File-level fields shared by every bank type, plus round-trip and relayout checks.
fn file_digest<B: Bank + Clone>(
    bytes: &[u8],
    f: &G2dFile<B>,
    lenient: bool,
    relayout: impl Fn(&mut B),
    coverage: &mut BTreeSet<String>,
) -> formatkit_core::Result<Value> {
    let out = f.to_bytes().map_err(|e| malformed("write", e))?;
    let roundtrip_ok = out == bytes;
    let mut g = f.clone();
    relayout(&mut g.bank);
    let canonical_relayout = g.to_bytes().ok().as_deref() == Some(bytes);
    coverage.insert(format!("version:{:#06x}", f.version));
    coverage.insert(format!("block-sizes:{:?}", f.block_sizes));
    coverage.insert(format!(
        "parse:{}",
        if lenient { "lenient" } else { "strict" }
    ));
    coverage.insert(format!(
        "relayout:{}",
        if canonical_relayout {
            "canonical"
        } else {
            "custom"
        }
    ));
    if !roundtrip_ok {
        coverage.insert("roundtrip:differs".into());
    }
    if !f.header_extension.is_empty() {
        coverage.insert("framing:header-extension".into());
    }
    if f.byte_order != 0xFEFF {
        coverage.insert(format!("framing:byte-order-{:04x}", f.byte_order));
    }
    if f.missing_blocks > 0 {
        coverage.insert("framing:missing-blocks".into());
    }
    if !f.slack.is_empty() {
        coverage.insert("framing:slack".into());
    }
    if !f.trailing.is_empty() {
        coverage.insert("framing:trailing".into());
    }
    let mut blocks = Vec::new();
    for b in &f.blocks {
        blocks.push(match b {
            FileBlock::Bank => json!("bank"),
            FileBlock::Labels(l) => {
                let raw = l.to_bytes();
                let (form, names) = match l {
                    LabelBlock::Names { names, .. } => ("names", names.len()),
                    LabelBlock::Raw(_) => ("raw", 0),
                };
                coverage.insert(format!("block:LABL-{form}"));
                json!({ "kind": "LABL", "form": form, "names": names, "hash": hash_bytes(&raw) })
            }
            FileBlock::UserExt(p) => {
                coverage.insert("block:UEXT".into());
                json!({ "kind": "UEXT", "len": p.len(), "hash": hash_bytes(p) })
            }
            FileBlock::Other { kind, payload } => {
                let k = String::from_utf8_lossy(kind).into_owned();
                coverage.insert(format!("block:other-{k}"));
                json!({ "kind": k, "len": payload.len(), "hash": hash_bytes(payload) })
            }
        });
    }
    Ok(json!({
        "roundtrip_ok": roundtrip_ok,
        "canonical_relayout": canonical_relayout,
        "lenient": lenient,
        "version": f.version,
        "header_extension": f.header_extension.len(),
        "slack": f.slack.len(),
        "trailing": f.trailing.len(),
        "blocks": blocks,
    }))
}

fn extension_atoms(ext: &Option<(u32, UserExBlock)>, coverage: &mut BTreeSet<String>) {
    if let Some((_, b)) = ext {
        coverage.insert(match b {
            UserExBlock::CellAttr { .. } => "ext:UCAT".to_string(),
            UserExBlock::AnimAttr { .. } => "ext:UAAT".to_string(),
            UserExBlock::Other { id, .. } => {
                format!("ext:other-{}", String::from_utf8_lossy(id))
            }
        });
    }
}

fn cell_bank_digest(b: &CellBank, coverage: &mut BTreeSet<String>) -> Value {
    coverage.insert(format!("mapping:{}", b.mapping.name()));
    coverage.insert(format!("bounding-rects:{}", b.has_bounding_rects()));
    if b.vram_transfer.is_some() {
        coverage.insert("vram-transfer".into());
    }
    if b.vram_transfer.as_ref().is_some_and(|v| v.last_size_cut) {
        coverage.insert("vram-transfer:last-size-cut".into());
    }
    if b.string_bank != 0 {
        coverage.insert("string-bank:nonzero".into());
    }
    if !b.gaps.is_empty() {
        coverage.insert("layout:gaps".into());
    }
    extension_atoms(&b.extended, coverage);
    let mut words = Vec::new();
    let mut oams = 0usize;
    for c in &b.cells {
        if c.flip_h() || c.flip_v() || c.flip_hv() {
            coverage.insert("cell:flip-attr".into());
        }
        if c.cell_attr & 0x0040 != 0 {
            coverage.insert("cell:radius-carry-bit".into());
        }
        words.extend_from_slice(&c.cell_attr.to_le_bytes());
        for o in &c.oams {
            oams += 1;
            coverage.insert(match o.effect() {
                ObjEffect::Normal { flip_h, flip_v } if flip_h || flip_v => "obj:flipped".into(),
                ObjEffect::Normal { .. } => "obj:normal".into(),
                ObjEffect::Affine { double: true, .. } => "obj:affine-double".into(),
                ObjEffect::Affine { .. } => "obj:affine".into(),
                ObjEffect::Hidden => "obj:hidden".to_string(),
            });
            coverage.insert(format!("obj-mode:{:?}", o.mode()));
            coverage.insert(format!("obj-bpp:{}", if o.is_8bpp() { 8 } else { 4 }));
            if o.mosaic() {
                coverage.insert("obj:mosaic".into());
            }
            for w in [o.attr0, o.attr1, o.attr2] {
                words.extend_from_slice(&w.to_le_bytes());
            }
        }
    }
    json!({
        "cell_bank_attr": b.cell_bank_attr,
        "mapping": b.mapping.to_u32(),
        "cells": b.cells.len(),
        "oams": oams,
        "vram_transfer": b.vram_transfer.as_ref().map(|v| v.cells.len()),
        "gaps": b.gaps.len(),
        "size": b.size,
        "records_hash": hash_bytes(&words),
        "json_hash": hash_bytes(json::cell_bank_json(b).to_string().as_bytes()),
    })
}

fn anim_bank_digest(b: &AnimBank, coverage: &mut BTreeSet<String>) -> Value {
    if !b.gaps.is_empty() {
        coverage.insert("layout:gaps".into());
    }
    if b.string_bank != 0 {
        coverage.insert("string-bank:nonzero".into());
    }
    extension_atoms(&b.extended, coverage);
    let mut frames = 0usize;
    let mut words = Vec::new();
    for s in &b.sequences {
        coverage.insert(format!("anim-type:{:?}", s.anim_type));
        coverage.insert(format!("element:{}", s.element.name()));
        coverage.insert(format!("play-mode:{}", s.play_mode.name()));
        if s.loop_start != 0 {
            coverage.insert("sequence:loop-start".into());
        }
        for f in &s.frames {
            frames += 1;
            words.extend_from_slice(&f.frames.to_le_bytes());
            match f.content {
                FrameContent::Index(i) => words.extend_from_slice(&i.to_le_bytes()),
                FrameContent::Srt(t) => {
                    for v in [t.index, t.rot_z] {
                        words.extend_from_slice(&v.to_le_bytes());
                    }
                    for v in [t.sx, t.sy] {
                        words.extend_from_slice(&v.to_le_bytes());
                    }
                    for v in [t.px, t.py] {
                        words.extend_from_slice(&v.to_le_bytes());
                    }
                }
                FrameContent::T { index, pad, px, py } => {
                    for v in [index, pad] {
                        words.extend_from_slice(&v.to_le_bytes());
                    }
                    for v in [px, py] {
                        words.extend_from_slice(&v.to_le_bytes());
                    }
                }
            }
        }
    }
    json!({
        "sequences": b.sequences.len(),
        "frames": frames,
        "num_total_frames": b.num_total_frames,
        "gaps": b.gaps.len(),
        "size": b.size,
        "records_hash": hash_bytes(&words),
        "json_hash": hash_bytes(json::anim_bank_json(b).to_string().as_bytes()),
    })
}

fn multicell_bank_digest(b: &MultiCellBank, coverage: &mut BTreeSet<String>) -> Value {
    if !b.gaps.is_empty() {
        coverage.insert("layout:gaps".into());
    }
    if b.string_bank != 0 {
        coverage.insert("string-bank:nonzero".into());
    }
    extension_atoms(&b.extended, coverage);
    let mut nodes = 0usize;
    let mut words = Vec::new();
    for m in &b.multicells {
        words.extend_from_slice(&m.num_cell_anim.to_le_bytes());
        for n in &m.nodes {
            nodes += 1;
            coverage.insert(format!("node-play:{}", n.play_mode().name()));
            if !n.visible() {
                coverage.insert("node:hidden".into());
            }
            for v in [n.anim_sequence_idx, n.node_attr] {
                words.extend_from_slice(&v.to_le_bytes());
            }
            for v in [n.x, n.y] {
                words.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    json!({
        "multicells": b.multicells.len(),
        "nodes": nodes,
        "gaps": b.gaps.len(),
        "size": b.size,
        "records_hash": hash_bytes(&words),
        "json_hash": hash_bytes(json::multicell_bank_json(b).to_string().as_bytes()),
    })
}

fn finish(
    coverage: BTreeSet<String>,
    file: Value,
    bank: Value,
    bytes: &[u8],
) -> formatkit_core::Result<Value> {
    with_file_hash(
        json!({ "coverage": coverage, "file": file, "bank": bank }),
        bytes,
    )
}

/// `nitro-ncer`.
struct NcerSubject;

impl Digest for NcerSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let (f, lenient) = parse(bytes, nds_g2d_cell::parse_ncer_with)?;
        let mut coverage = BTreeSet::new();
        let file = file_digest(bytes, &f, lenient, CellBank::relayout, &mut coverage)?;
        let bank = cell_bank_digest(&f.bank, &mut coverage);
        finish(coverage, file, bank, bytes)
    }
}

/// `nitro-nanr` (`multi == false`) and `nitro-nmar` (`multi == true`).
struct AnimSubject {
    multi: bool,
}

impl Digest for AnimSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let (f, lenient) = if self.multi {
            parse(bytes, nds_g2d_cell::parse_nmar_with)?
        } else {
            parse(bytes, nds_g2d_cell::parse_nanr_with)?
        };
        let mut coverage = BTreeSet::new();
        let file = file_digest(bytes, &f, lenient, AnimBank::relayout, &mut coverage)?;
        let bank = anim_bank_digest(&f.bank, &mut coverage);
        finish(coverage, file, bank, bytes)
    }
}

/// `nitro-nmcr`.
struct NmcrSubject;

impl Digest for NmcrSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let (f, lenient) = parse(bytes, nds_g2d_cell::parse_nmcr_with)?;
        let mut coverage = BTreeSet::new();
        let file = file_digest(bytes, &f, lenient, MultiCellBank::relayout, &mut coverage)?;
        let bank = multicell_bank_digest(&f.bank, &mut coverage);
        finish(coverage, file, bank, bytes)
    }
}

const CELL_RENDER: &str = "nitro-cell-render";

fn sidecar(args: &Args, role: &str) -> formatkit_core::Result<Vec<u8>> {
    let name = args
        .str(role)
        .ok_or_else(|| malformed("args", format!("missing {role} sidecar")))?;
    let path = corpus_root(&format!("{CELL_RENDER} {role} sidecar"))
        .ok_or_else(|| malformed("corpus", "no corpus configured"))?
        .join(CELL_RENDER)
        .join(name);
    std::fs::read(&path).map_err(|e| malformed(role, e))
}

/// `nitro-cell-render`: every cell drawn with the named character data and palette.
struct CellRenderSubject;

impl Digest for CellRenderSubject {
    fn digest(&self, bytes: &[u8], args: &Args) -> formatkit_core::Result<Value> {
        let (f, lenient) = parse(bytes, nds_g2d_cell::parse_ncer_with)?;
        let chars = nds_g2d::CharacterFile::parse(&sidecar(args, "character")?)
            .map_err(|e| malformed("character", e))?;
        let palette = nds_g2d::PaletteFile::parse(&sidecar(args, "palette")?)
            .map_err(|e| malformed("palette", e))?;
        let c = chars.characters();
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("mapping:{}", f.bank.mapping.name()));
        coverage.insert(format!("char-layout:{:?}", c.layout()));
        coverage.insert(format!("bpp:{:?}", c.bpp()));
        coverage.insert(format!(
            "parse:{}",
            if lenient { "lenient" } else { "strict" }
        ));
        if f.bank.vram_transfer.is_some() {
            coverage.insert("vram-transfer".into());
        }
        let gfx = Graphics {
            chars: c,
            palette: palette.palette(),
        };
        let mut cells = Vec::new();
        let (mut missing_chars, mut objs, mut empty) = (0usize, 0usize, 0usize);
        for i in 0..f.bank.cells.len() {
            match render_cell(&f.bank, i, &gfx) {
                Some(r) => {
                    missing_chars += r.missing_chars;
                    objs += r.objs;
                    cells.push(json!([
                        r.image.width,
                        r.image.height,
                        r.origin.0,
                        r.origin.1,
                        hash_bytes(&r.image.rgba)
                    ]));
                }
                None => {
                    empty += 1;
                    cells.push(Value::Null);
                }
            }
        }
        if missing_chars > 0 {
            coverage.insert("render:missing-chars".into());
        }
        if empty > 0 {
            coverage.insert("render:empty-cells".into());
        }
        with_file_hash(
            json!({
                "coverage": coverage,
                "cells": f.bank.cells.len(),
                "objs_drawn": objs,
                "missing_chars": missing_chars,
                "empty_cells": empty,
                "renders_hash": hash_bytes(Value::Array(cells).to_string().as_bytes()),
            }),
            bytes,
        )
    }
}

#[test]
fn nitro_ncer_matches_spec() {
    formatkit_corpus_test::run_dir("nitro-ncer", &NcerSubject);
}

#[test]
fn nitro_nanr_matches_spec() {
    formatkit_corpus_test::run_dir("nitro-nanr", &AnimSubject { multi: false });
}

#[test]
fn nitro_nmar_matches_spec() {
    formatkit_corpus_test::run_dir("nitro-nmar", &AnimSubject { multi: true });
}

#[test]
fn nitro_nmcr_matches_spec() {
    formatkit_corpus_test::run_dir("nitro-nmcr", &NmcrSubject);
}

#[test]
fn nitro_cell_render_matches_spec() {
    formatkit_corpus_test::run_dir(CELL_RENDER, &CellRenderSubject);
}
