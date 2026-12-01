//! Golden-corpus tests over real G3D files (see `CONVENTIONS.md`, "Corpus tests").
//!
//! - `g3d-bmd0`: one model file per sample. The digest records every model's info
//!   fields, dictionary tree checks, SBC command kinds, the bind-pose evaluation
//!   (triangle count, warning kinds, envelope rest-pose check), a hash of the glTF
//!   binary, and decoded RGBA hashes of any embedded textures.
//! - `g3d-btx0`: one texture file per sample: texture formats and every bound or
//!   guessed texture/palette pair decoded to an RGBA hash.
//!
//! Both record whether the file writes back byte-identically. Skips unless
//! `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::{BTreeMap, BTreeSet};

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use nds_g3d::model::NodeRot;
use nds_g3d::sbc::SbcCmd;
use nds_g3d::{G3dBlock, G3dFile, ResDict, TexSet, SIG_BMD0, SIG_BTX0};
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn dict_json(d: &ResDict, coverage: &mut BTreeSet<String>) -> Value {
    let canonical = d.tree_is_canonical();
    let all_found = d
        .entries
        .iter()
        .enumerate()
        .all(|(i, e)| d.find(&e.name) == Some(i));
    if !canonical {
        coverage.insert("dict:non-canonical-tree".into());
    }
    if !all_found {
        coverage.insert("dict:name-not-found".into());
    }
    if d.dummy != 0 {
        coverage.insert("dict:dummy-nonzero".into());
    }
    json!({
        "entries": d.len(),
        "canonical_tree": canonical,
        "all_names_found": all_found,
        "dummy": d.dummy,
        "names_hash": hash_bytes(
            &d.entries.iter().flat_map(|e| e.name.0).collect::<Vec<u8>>()
        ),
    })
}

fn sbc_kind(c: &SbcCmd) -> &'static str {
    match c {
        SbcCmd::Nop { .. } => "nop",
        SbcCmd::Ret { .. } => "ret",
        SbcCmd::Node { .. } => "node",
        SbcCmd::Mtx { .. } => "mtx",
        SbcCmd::Mat { .. } => "mat",
        SbcCmd::Shp { .. } => "shp",
        SbcCmd::NodeDesc { .. } => "nodedesc",
        SbcCmd::Billboard { y_only: false, .. } => "bb",
        SbcCmd::Billboard { y_only: true, .. } => "bby",
        SbcCmd::NodeMix { .. } => "nodemix",
        SbcCmd::CallDl { .. } => "calldl",
        SbcCmd::PosScale { .. } => "posscale",
        SbcCmd::EnvMap { .. } => "envmap",
        SbcCmd::PrjMap { .. } => "prjmap",
    }
}

/// Texture block digest: formats, gaps, and every export pair decoded.
fn textures_json(
    t: &TexSet,
    bindings: &[(Option<nds_g3d::ResName>, Option<nds_g3d::ResName>)],
    coverage: &mut BTreeSet<String>,
) -> formatkit_core::Result<Value> {
    let mut formats = Vec::new();
    for i in 0..t.num_textures() {
        let p = t
            .texture(i)
            .ok_or_else(|| malformed("texture", format!("{i} out of range")))?;
        coverage.insert(format!("texture:{}", p.format().name()));
        if p.color0_transparent() {
            coverage.insert("texture:color0-transparent".into());
        }
        formats.push(json!([p.format().name(), p.width(), p.height()]));
    }
    if t.tex_info.ofs_dict_zero || t.tex4x4_info.ofs_dict_zero {
        coverage.insert("tex:ofs-dict-zero".into());
    }
    if t.size_counts_pools {
        coverage.insert("tex:size-counts-pools".into());
    }
    if t.tex4x4_size_with_idx {
        coverage.insert("tex:4x4-size-with-idx".into());
    }
    if t.size_to_texels.is_some() {
        coverage.insert("tex:size-to-texels".into());
    }
    match t.pltt_dict {
        nds_g3d::tex::PlttDictPlacement::Own => {}
        nds_g3d::tex::PlttDictPlacement::Unset => {
            coverage.insert("tex:pltt-dict-unset".into());
        }
        nds_g3d::tex::PlttDictPlacement::SharedWithTextures => {
            coverage.insert("tex:pltt-dict-shared".into());
        }
    }
    if t.dict_pltt.size_unit != 4 && !t.dict_pltt.is_empty() {
        coverage.insert(format!("tex:pltt-dict-unit-{}", t.dict_pltt.size_unit));
    }
    if !t.aliases.is_empty() {
        coverage.insert("tex:pool-alias".into());
    }
    if t.short_pool.is_some() {
        coverage.insert("tex:short-last-pool".into());
    }
    if t.pltt_dict_overlap > 0 {
        coverage.insert("tex:pltt-dict-overlap".into());
    }
    if t.offset_base.is_some() {
        coverage.insert("tex:offsets-block-relative".into());
    }
    let palette_only = t.tex_data.is_empty() && t.tex4x4_data.is_empty();
    if palette_only {
        coverage.insert("tex:palette-only".into());
    }
    let gaps: Vec<usize> = t.gaps.iter().map(Vec::len).collect();
    for (k, g) in t.gaps.iter().enumerate() {
        if !g.is_empty() {
            coverage.insert(format!("tex:gap-{k}"));
        }
    }
    let mut pairs = Vec::new();
    for (ti, pi, bound) in t.pairs(bindings).into_iter().filter(|_| !palette_only) {
        coverage.insert(format!("pair:{}", if bound { "bound" } else { "guessed" }));
        let needs = t.texture(ti).map_or(0, |p| p.format().palette_colors());
        let d = if pi.is_none() && needs > 0 && t.dict_pltt.is_empty() && !t.pltt_data.is_empty() {
            // No palette dictionary: the palette data from its start.
            coverage.insert("pair:no-dictionary-pool-start".into());
            t.decode_with_colors(ti, &t.pltt_data)
        } else if pi.is_none() && needs > 0 && t.dict_pltt.is_empty() {
            // No palette in the block: a fixed grey ramp, as the asset export uses.
            coverage.insert("pair:no-palette".into());
            let ramp: Vec<u8> = (0..needs)
                .flat_map(|i| {
                    let v = (i * 31 / (needs - 1).max(1)) as u16;
                    (v | v << 5 | v << 10).to_le_bytes()
                })
                .collect();
            t.decode_with_colors(ti, &ramp)
        } else {
            t.decode(ti, pi)
        }
        .map_err(|e| malformed(&format!("texture {ti} decode"), e))?;
        if d.missing_colors > 0 {
            coverage.insert("pair:colors-past-palette".into());
        }
        if d.has_alpha {
            coverage.insert("pair:alpha".into());
        }
        pairs.push(json!({
            "texture": ti,
            "palette": pi,
            "bound": bound,
            "size": [d.image.width, d.image.height],
            "missing_colors": d.missing_colors,
            "rgba_hash": hash_bytes(&d.image.rgba),
        }));
    }
    let dict_tex = dict_json(&t.dict_tex, coverage);
    let dict_pltt = dict_json(&t.dict_pltt, coverage);
    Ok(json!({
        "dict_tex": dict_tex,
        "dict_pltt": dict_pltt,
        "formats": formats,
        "palettes": t.dict_pltt.len(),
        "gaps": gaps,
        "tex_data_hash": hash_bytes(&t.tex_data),
        "pltt_data_hash": hash_bytes(&t.pltt_data),
        "pairs": pairs,
    }))
}

fn framing(file: &G3dFile, bytes: &[u8], coverage: &mut BTreeSet<String>) -> bool {
    let roundtrip_ok = file.write() == bytes;
    if !roundtrip_ok {
        coverage.insert("roundtrip:differs".into());
    }
    if !file.trailing.is_empty() {
        coverage.insert("framing:trailing".into());
    }
    if !file.slack.is_empty() {
        coverage.insert("framing:slack".into());
    }
    if file.gaps.iter().any(|g| !g.is_empty()) {
        coverage.insert("framing:block-gap".into());
    }
    coverage.insert(format!("version:{:#06x}", file.header.version));
    roundtrip_ok
}

fn parse(bytes: &[u8], sig: [u8; 4]) -> formatkit_core::Result<G3dFile> {
    if bytes.get(..4) != Some(&sig[..]) {
        return Err(malformed("signature", "not this key's file kind"));
    }
    G3dFile::parse(bytes).map_err(|e| malformed("parse", e))
}

struct Bmd0Subject;

impl Digest for Bmd0Subject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let f = parse(bytes, SIG_BMD0)?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = framing(&f, bytes, &mut coverage);
        let ms = f
            .models()
            .ok_or_else(|| malformed("models", "BMD0 without a model block"))?;
        let mut models = Vec::new();
        let mut bindings = Vec::new();
        for m in &ms.models {
            if m.layout == nds_g3d::model::ModelLayout::Version1 {
                coverage.insert("model:layout-version1".into());
            }
            coverage.insert(format!("scaling-rule:{}", m.info.scaling_rule));
            coverage.insert(format!("tex-mtx-mode:{}", m.info.tex_mtx_mode));
            let mut sbc: BTreeMap<&str, usize> = BTreeMap::new();
            for c in &m.sbc.commands {
                let k = sbc_kind(c);
                coverage.insert(format!("sbc:{k}"));
                *sbc.entry(k).or_default() += 1;
            }
            let pivots = m
                .nodes
                .nodes
                .iter()
                .filter(|n| matches!(n.rot, Some(NodeRot::Pivot { .. })))
                .count();
            if pivots > 0 {
                coverage.insert("node:pivot-rotation".into());
            }
            let pad_words: usize = m
                .shapes
                .shapes
                .iter()
                .map(|s| s.dl.packets.iter().filter(|p| p.pad).count())
                .sum();
            if pad_words > 0 {
                coverage.insert("dl:pad-word".into());
            }
            if !m.evp.is_empty() {
                coverage.insert("model:envelope".into());
            }
            let dicts: Vec<Value> = [
                &m.nodes.dict,
                &m.materials.dict,
                &m.materials.dict_tex_to_mat,
                &m.materials.dict_pltt_to_mat,
                &m.shapes.dict,
            ]
            .into_iter()
            .map(|d| dict_json(d, &mut coverage))
            .collect();
            let sc = nds_g3d::scene::evaluate(m).map_err(|e| malformed("evaluate", e))?;
            let warnings: BTreeSet<&str> = sc.warnings.iter().map(|w| w.kind()).collect();
            for w in &warnings {
                coverage.insert(format!("warning:{w}"));
            }
            // Rest pose: world(node) · invM(node) should be the identity.
            let (mut rest_ok, mut rest_off) = (0usize, 0usize);
            for (i, e) in m.evp.iter().enumerate() {
                let Some(w) = sc.node_world.get(i).copied().flatten() else {
                    continue;
                };
                let inv: Vec<f64> = e.inv_m.iter().map(|&x| nds_g3d::fx32(x)).collect();
                let r = nds_g3d::scene::mul(&w, &nds_g3d::scene::from_rowvec43(&inv));
                let err = (0..16)
                    .map(|k| (r[k / 4][k % 4] - if k / 4 == k % 4 { 1.0 } else { 0.0 }).abs())
                    .fold(0.0, f64::max);
                if err < 0.05 {
                    rest_ok += 1;
                } else {
                    rest_off += 1;
                }
            }
            if rest_off > 0 {
                coverage.insert("envelope:rest-pose-off".into());
            }
            bindings.extend(m.materials.bindings());
            models.push(json!({
                "nodes": m.nodes.nodes.len(),
                "materials": m.materials.dict.len(),
                "shapes": m.shapes.shapes.len(),
                "scaling_rule": m.info.scaling_rule,
                "tex_mtx_mode": m.info.tex_mtx_mode,
                "num_vertex": m.info.num_vertex,
                "num_polygon": m.info.num_polygon,
                "sbc": sbc,
                "pivot_nodes": pivots,
                "dl_pad_words": pad_words,
                "envelopes": m.evp.len(),
                "envelope_rest_ok": rest_ok,
                "envelope_rest_off": rest_off,
                "dicts": dicts,
                "triangles": sc.triangle_count(),
                "warnings": warnings,
            }));
        }
        let glb = nds_g3d::gltf::export_file(&f, None, 0).map_err(|e| malformed("gltf", e))?;
        let textures = match f.textures() {
            Some(t) => {
                coverage.insert("block:embedded-textures".into());
                textures_json(t, &bindings, &mut coverage)?
            }
            None => Value::Null,
        };
        let app: Vec<Value> = f
            .blocks
            .iter()
            .filter_map(|b| match b {
                G3dBlock::App(raw) => Some(json!({"len": raw.len(), "hash": hash_bytes(raw)})),
                _ => None,
            })
            .collect();
        if !app.is_empty() {
            coverage.insert("block:app-trailing".into());
        }
        let mut doc = json!({
            "coverage": coverage,
            "roundtrip_ok": roundtrip_ok,
            "version": f.header.version,
            "model_dict": dict_json(&ms.dict, &mut BTreeSet::new()),
            "models": models,
            "glb_hash": hash_bytes(&glb.glb),
            "glb_warnings": glb.warnings.len(),
            "textures": textures,
        });
        if !app.is_empty() {
            doc["app_blocks"] = json!(app);
        }
        with_file_hash(doc, bytes)
    }
}

struct Btx0Subject;

impl Digest for Btx0Subject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let f = parse(bytes, SIG_BTX0)?;
        let mut coverage = BTreeSet::new();
        let roundtrip_ok = framing(&f, bytes, &mut coverage);
        let t = f
            .textures()
            .ok_or_else(|| malformed("textures", "BTX0 without a texture block"))?;
        let textures = textures_json(t, &[], &mut coverage)?;
        with_file_hash(
            json!({
                "coverage": coverage,
                "roundtrip_ok": roundtrip_ok,
                "version": f.header.version,
                "textures": textures,
            }),
            bytes,
        )
    }
}

#[test]
fn g3d_bmd0_matches_spec() {
    formatkit_corpus_test::run_dir("g3d-bmd0", &Bmd0Subject);
}

#[test]
fn g3d_btx0_matches_spec() {
    formatkit_corpus_test::run_dir("g3d-btx0", &Btx0Subject);
}
