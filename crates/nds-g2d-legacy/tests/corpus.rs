//! Golden-corpus tests over NITRO-CHARACTER files, ntexconv outputs and other
//! NITRO-framed 2D files (see `CONVENTIONS.md`, "Corpus tests").
//!
//! Keys, one digest each:
//!
//! - `legacy-nccg`, `legacy-nccl`, `legacy-ncsc`, `legacy-ncob`, `legacy-ncmc`: the five
//!   NITRO-CHARACTER data files;
//! - `legacy-framed`: NITRO-framed files with no official layout, including the typed
//!   palette and BG blocks;
//! - `legacy-ntbg`: the same view over `NTBG` files, whose blocks are all typed;
//! - `legacy-nbf-set`: an NBF set (character or screen file as the sample, the other
//!   members named in `args`), its inferred shape and render;
//! - `legacy-ntf-set`: an NTF set (texel file as the sample, palette and palette index
//!   named in `args`), its inferred shape and decode.
//!
//! The set samples carry `args.primary` (the sample's own role), so a set member that is
//! not a set's sample is recognized as outside the view.
//!
//! Digests record parsed fields, whether files write back byte-identically and content
//! hashes of decoded output. Skips unless `FORMATKIT_CORPUS_DIR` is set; run through
//! `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{corpus_root, hash_bytes, with_file_hash, Args, Digest};
use nds_g2d::PaletteOptions;
use nds_g2d_legacy::framed::{BgData, CountedPalette, ObjData, TilePalettes};
use nds_g2d_legacy::render::{gray_ramp, render_bgdt, render_ncg, render_objd};
use nds_g2d_legacy::{
    FramedBody, FramedFile, NbfSet, NcBlock, NcFile, NcKind, NtfSet, RawCharacters, RawPalette,
    RawPaletteIndex, RawScreen, RawTexels,
};
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn u16_bytes(v: &[u16]) -> Vec<u8> {
    v.iter().flat_map(|c| c.to_le_bytes()).collect()
}

fn roundtrip(bytes: &[u8], out: &[u8], coverage: &mut BTreeSet<String>) -> bool {
    let ok = out == bytes;
    if !ok {
        coverage.insert("roundtrip:differs".into());
    }
    ok
}

/// A block or file signature: the trimmed text when printable, else its hex bytes.
fn kind_name(kind: &[u8; 4]) -> String {
    if kind.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        String::from_utf8_lossy(kind).trim().to_string()
    } else {
        format!(
            "hex-{}",
            kind.iter().map(|b| format!("{b:02x}")).collect::<String>()
        )
    }
}

/// One NITRO-CHARACTER file kind.
struct NcSubject {
    kind: NcKind,
}

impl Digest for NcSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let (f, stripped) = match NcFile::parse(bytes) {
            Ok(f) => (f, false),
            Err(e) => (
                NcFile::parse_lenient(bytes).map_err(|_| malformed("parse", e))?,
                true,
            ),
        };
        if f.kind != self.kind {
            return Err(malformed("kind", "other NITRO-CHARACTER file kind"));
        }
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        coverage.insert(format!("version:{:#06x}", f.frame.version));
        if stripped && !f.missing_required().is_empty() {
            coverage.insert("variant:stripped".into());
        }
        if f.frame.declared_file_size.is_some() {
            coverage.insert("framing:cut".into());
        }
        let layout: Vec<String> = f.blocks.iter().map(|b| kind_name(&b.kind())).collect();
        for k in &layout {
            coverage.insert(format!("block:{k}"));
        }
        if f.link().is_some_and(|l| l.padding.is_empty()) {
            coverage.insert("link:unterminated".into());
        }
        if f.link()
            .is_some_and(|l| l.text.is_empty() && l.padding.is_empty())
        {
            coverage.insert("link:empty".into());
        }
        if !f.frame.header_extension.is_empty() {
            coverage.insert("framing:header-extension".into());
        }
        if !f.frame.slack.is_empty() {
            coverage.insert("framing:slack".into());
        }
        if !f.frame.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        let mut decoded = serde_json::Map::new();
        if let Some(c) = f.char_block() {
            coverage.insert(format!("bit-mode:{:?}", c.bit_mode));
            let r = render_ncg(&f, &gray_ramp(c.bit_mode.bpp()), PaletteOptions::default())
                .map_err(|e| malformed("render", e))?;
            decoded.insert(
                "char".into(),
                json!({
                    "width": c.width,
                    "height": c.height,
                    "data_hash": hash_bytes(&c.data),
                    "sheet_rgba_hash": hash_bytes(&r.image.rgba),
                }),
            );
        }
        if let Some(p) = f.palette() {
            decoded.insert(
                "palette".into(),
                json!({
                    "color_number": p.color_number,
                    "palette_number": p.palette_number,
                    "colors_hash": hash_bytes(&u16_bytes(&p.colors)),
                }),
            );
        }
        if let Some(s) = f.screen() {
            coverage.insert(format!("screen-bit-mode:{:?}", s.bit_mode));
            coverage.insert(format!("screen-affine:{}", s.is_affine()));
            decoded.insert(
                "screen".into(),
                json!({
                    "width": s.width,
                    "height": s.height,
                    "rotate_mode": s.rotate_mode,
                    "data_hash": hash_bytes(&s.data),
                }),
            );
        }
        if f.blocks.iter().any(|b| matches!(b, NcBlock::Extr(_))) {
            coverage.insert("extension-data".into());
        }
        let export = nds_g2d_legacy::json::nc_to_json(&f);
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "version": f.frame.version,
                "byte_order": f.frame.byte_order,
                "blocks": layout,
                "decoded": decoded,
                "json_hash": hash_bytes(export.to_string().as_bytes()),
            }),
            bytes,
        )
    }
}

/// `legacy-framed`.
struct FramedSubject;

impl Digest for FramedSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let f = FramedFile::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = roundtrip(bytes, &f.to_bytes(), &mut coverage);
        let sig = kind_name(&f.header.signature.0);
        coverage.insert(format!("signature:{sig}"));
        coverage.insert(format!("version:{:#06x}", f.header.version));
        coverage.insert(format!("header-size:{}", f.header.header_size));
        match &f.body {
            FramedBody::Blocks { slack, .. } => {
                coverage.insert("body:blocks".into());
                if !slack.is_empty() {
                    coverage.insert("framing:slack".into());
                }
            }
            FramedBody::Opaque(_) => {
                coverage.insert("body:opaque".into());
            }
        }
        if !f.trailing.is_empty() {
            coverage.insert("framing:trailing".into());
        }
        if f.is_cut() {
            coverage.insert("framing:cut".into());
        }
        let mut blocks = Vec::new();
        let mut colors: Option<Vec<u16>> = None;
        let mut bg: Option<BgData> = None;
        let mut obj: Option<ObjData> = None;
        for b in f.blocks() {
            let k = kind_name(&b.kind.0);
            coverage.insert(format!("block:{sig}/{k}"));
            let mut entry =
                json!({ "kind": k, "len": b.payload.len(), "hash": hash_bytes(&b.payload) });
            match (sig.as_str(), k.as_str()) {
                ("NTPL" | "NTBG", "PALT") => {
                    let p = CountedPalette::parse(&b.payload).map_err(|e| malformed("PALT", e))?;
                    roundtrip(&b.payload, &p.to_bytes(), &mut coverage);
                    entry["colors_hash"] = json!(hash_bytes(&u16_bytes(&p.colors)));
                    colors = Some(p.colors);
                }
                ("NTBG", "BGDT") => {
                    let g = BgData::parse(&b.payload).map_err(|e| malformed("BGDT", e))?;
                    roundtrip(&b.payload, &g.to_bytes(), &mut coverage);
                    coverage.insert(format!("bgdt:bpp{}-entry{}", g.bpp_code, g.entry_bytes));
                    if !g.screen_pad.is_empty() {
                        coverage.insert("bgdt:screen-padding".into());
                    }
                    entry["size"] = json!([g.width, g.height]);
                    bg = Some(g);
                }
                ("NTBG", "OBJD") => {
                    let g = ObjData::parse(&b.payload).map_err(|e| malformed("OBJD", e))?;
                    roundtrip(&b.payload, &g.to_bytes(), &mut coverage);
                    coverage.insert(format!("objd:format{:#x}", g.format));
                    entry["size"] = json!([g.cols, g.rows]);
                    entry["cell"] = json!(g.cell_size());
                    obj = Some(g);
                }
                ("NTBG", "DFPL") => {
                    let g = TilePalettes::parse(&b.payload).map_err(|e| malformed("DFPL", e))?;
                    roundtrip(&b.payload, &g.to_bytes(), &mut coverage);
                    entry["values"] = json!(g.values.len());
                }
                _ => {}
            }
            blocks.push(entry);
        }
        let rendered = match (&bg, &obj) {
            (Some(g), _) => Some(
                render_bgdt(
                    g,
                    colors.as_deref().unwrap_or(&gray_ramp(g.bpp())),
                    PaletteOptions::default(),
                )
                .map_err(|e| malformed("render", e))?,
            ),
            (None, Some(g)) => Some(
                render_objd(
                    g,
                    colors.as_deref().unwrap_or(&gray_ramp(nds_g2d::Bpp::Eight)),
                    PaletteOptions::default(),
                )
                .map_err(|e| malformed("render", e))?,
            ),
            _ => None,
        };
        let render = match rendered {
            Some(r) => json!({
                "width": r.image.width,
                "height": r.image.height,
                "missing_chars": r.missing_chars,
                "missing_colors": r.missing_colors,
                "rgba_hash": hash_bytes(&r.image.rgba),
            }),
            None => Value::Null,
        };
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "signature": sig,
                "version": f.header.version,
                "byte_order": f.header.byte_order,
                "file_size": f.header.file_size,
                "header_size": f.header.header_size,
                "data_blocks": f.header.data_blocks,
                "header_extension": f.header_extension.len(),
                "trailing": f.trailing.len(),
                "blocks": blocks,
                "render": render,
                "json_hash": hash_bytes(f.to_json().to_string().as_bytes()),
            }),
            bytes,
        )
    }
}

fn sidecar(key: &str, args: &Args, role: &str) -> formatkit_core::Result<Option<Vec<u8>>> {
    let Some(name) = args.str(role) else {
        return Ok(None);
    };
    let path = corpus_root(&format!("{key} {role} sidecar"))
        .ok_or_else(|| malformed("corpus", "no corpus configured"))?
        .join(key)
        .join(name);
    std::fs::read(&path)
        .map(Some)
        .map_err(|e| malformed(role, e))
}

/// Parse an optional member, recording whether it writes back exactly.
fn member<T>(
    bytes: Option<Vec<u8>>,
    role: &str,
    parse: impl Fn(&[u8]) -> nds_g2d::Result<T>,
    write: impl Fn(&T) -> Vec<u8>,
    coverage: &mut BTreeSet<String>,
) -> formatkit_core::Result<Option<T>> {
    let Some(b) = bytes else {
        coverage.insert(format!("member:{role}-absent"));
        return Ok(None);
    };
    let v = parse(&b).map_err(|e| malformed(role, e))?;
    roundtrip(&b, &write(&v), coverage);
    Ok(Some(v))
}

const NBF_SET: &str = "legacy-nbf-set";
const NTF_SET: &str = "legacy-ntf-set";

/// `legacy-nbf-set`: `args.primary` says whether the sample is the character or the
/// screen file.
struct NbfSetSubject;

impl Digest for NbfSetSubject {
    fn digest(&self, bytes: &[u8], args: &Args) -> formatkit_core::Result<Value> {
        let primary = args
            .str("primary")
            .ok_or_else(|| malformed("args", "missing primary role"))?;
        let mut coverage = BTreeSet::new();
        let get = |role: &str| -> formatkit_core::Result<Option<Vec<u8>>> {
            if role == primary {
                Ok(Some(bytes.to_vec()))
            } else {
                sidecar(NBF_SET, args, role)
            }
        };
        let (c, s, p) = (get("characters")?, get("screen")?, get("palette")?);
        if primary != "characters" && primary != "screen" {
            return Err(malformed("args", "primary must be characters or screen"));
        }
        // The engine-wrapped form (size prefixes) is read only when the plain one fails.
        let prefixed = NbfSet::from_files(p.as_deref(), c.as_deref(), s.as_deref()).1;
        if prefixed {
            coverage.insert("variant:size-prefixed".into());
        }
        let set = NbfSet {
            characters: member(
                c,
                "characters",
                if prefixed {
                    RawCharacters::parse_prefixed
                } else {
                    RawCharacters::parse
                },
                RawCharacters::to_bytes,
                &mut coverage,
            )?,
            screen: member(
                s,
                "screen",
                if prefixed {
                    RawScreen::parse_prefixed
                } else {
                    RawScreen::parse
                },
                RawScreen::to_bytes,
                &mut coverage,
            )?,
            palette: member(
                p,
                "palette",
                if prefixed {
                    RawPalette::parse_prefixed
                } else {
                    RawPalette::parse
                },
                RawPalette::to_bytes,
                &mut coverage,
            )?,
        };
        if set
            .characters
            .as_ref()
            .is_some_and(|c| !c.trailer.is_empty())
        {
            coverage.insert("characters:text-trailer".into());
        }
        let shape = match set.infer() {
            Ok(shape) => shape,
            // Texels too few for any 8x8 texture in the inferred format: the set
            // verifies but has no shape to draw.
            Err(e) => {
                coverage.insert("shape:none".into());
                return with_file_hash(
                    json!({"coverage": coverage, "shape": Value::Null,
                           "reason_hash": hash_bytes(e.to_string().as_bytes())}),
                    bytes,
                );
            }
        };
        coverage.insert(format!("kind:{}", shape.kind.name()));
        coverage.insert(format!("bpp:{:?}", shape.bpp));
        if shape.screen_extra > 0 {
            coverage.insert("screen:extra".into());
        }
        let render = match set.render(&shape) {
            Ok(r) => json!({
                "width": r.image.width,
                "height": r.image.height,
                "missing_chars": r.missing_chars,
                "missing_colors": r.missing_colors,
                "rgba_hash": hash_bytes(&r.image.rgba),
            }),
            Err(_) => {
                coverage.insert("render:refused".into());
                Value::Null
            }
        };
        with_file_hash(
            json!({
                "coverage": coverage,
                "kind": shape.kind.name(),
                "width": shape.width,
                "height": shape.height,
                "screen_extra": shape.screen_extra,
                "notes": shape.notes.len(),
                "notes_hash": hash_bytes(shape.notes.join("\n").as_bytes()),
                "render": render,
            }),
            bytes,
        )
    }
}

/// `legacy-ntf-set`: the sample is the texel file (`args.primary == "texels"`).
struct NtfSetSubject;

impl Digest for NtfSetSubject {
    fn digest(&self, bytes: &[u8], args: &Args) -> formatkit_core::Result<Value> {
        if args.str("primary") != Some("texels") {
            return Err(malformed("args", "missing primary role"));
        }
        let mut coverage = BTreeSet::new();
        let texels = member(
            Some(bytes.to_vec()),
            "texels",
            RawTexels::parse,
            RawTexels::to_bytes,
            &mut coverage,
        )?;
        let palette = sidecar(NTF_SET, args, "palette")?;
        match &palette {
            None => {
                coverage.insert("member:palette-absent".into());
            }
            Some(p) if p.is_empty() => {
                coverage.insert("palette:empty".into());
            }
            Some(_) => {}
        }
        let index = member(
            sidecar(NTF_SET, args, "index")?,
            "index",
            RawPaletteIndex::parse,
            RawPaletteIndex::to_bytes,
            &mut coverage,
        )?;
        let set = NtfSet {
            texels,
            palette,
            index,
        };
        let shape = match set.infer() {
            Ok(shape) => shape,
            // Texels too few for any 8x8 texture in the inferred format: the set
            // verifies but has no shape to draw.
            Err(e) => {
                coverage.insert("shape:none".into());
                return with_file_hash(
                    json!({"coverage": coverage, "shape": Value::Null,
                           "reason_hash": hash_bytes(e.to_string().as_bytes())}),
                    bytes,
                );
            }
        };
        coverage.insert(format!("format:{}", shape.format.name()));
        if shape.texel_extra > 0 {
            coverage.insert("texels:extra".into());
        }
        let render = match set.render(&shape) {
            Ok(img) => json!({
                "width": img.width,
                "height": img.height,
                "rgba_hash": hash_bytes(&img.rgba),
            }),
            Err(_) => {
                coverage.insert("render:refused".into());
                Value::Null
            }
        };
        with_file_hash(
            json!({
                "coverage": coverage,
                "format": shape.format.name(),
                "width": shape.width,
                "height": shape.height,
                "texel_extra": shape.texel_extra,
                "notes": shape.notes.len(),
                "notes_hash": hash_bytes(shape.notes.join("\n").as_bytes()),
                "render": render,
            }),
            bytes,
        )
    }
}

#[test]
fn legacy_nccg_matches_spec() {
    formatkit_corpus_test::run_dir(
        "legacy-nccg",
        &NcSubject {
            kind: NcKind::Character,
        },
    );
}

#[test]
fn legacy_nccl_matches_spec() {
    formatkit_corpus_test::run_dir(
        "legacy-nccl",
        &NcSubject {
            kind: NcKind::Palette,
        },
    );
}

#[test]
fn legacy_ncsc_matches_spec() {
    formatkit_corpus_test::run_dir(
        "legacy-ncsc",
        &NcSubject {
            kind: NcKind::Screen,
        },
    );
}

#[test]
fn legacy_ncob_matches_spec() {
    formatkit_corpus_test::run_dir("legacy-ncob", &NcSubject { kind: NcKind::Cell });
}

#[test]
fn legacy_ncmc_matches_spec() {
    formatkit_corpus_test::run_dir(
        "legacy-ncmc",
        &NcSubject {
            kind: NcKind::MultiCell,
        },
    );
}

#[test]
fn legacy_framed_matches_spec() {
    formatkit_corpus_test::run_dir("legacy-framed", &FramedSubject);
}

/// `legacy-ntbg`: the same view over `NTBG` files only (typed palette, BG, OBJ grid and
/// tile palette blocks).
#[test]
fn legacy_ntbg_matches_spec() {
    formatkit_corpus_test::run_dir("legacy-ntbg", &FramedSubject);
}

#[test]
fn legacy_nbf_set_matches_spec() {
    formatkit_corpus_test::run_dir(NBF_SET, &NbfSetSubject);
}

#[test]
fn legacy_ntf_set_matches_spec() {
    formatkit_corpus_test::run_dir(NTF_SET, &NtfSetSubject);
}
