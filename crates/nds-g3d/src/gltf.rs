//! glTF 2.0 (binary `.glb`) export of a model in its bind pose.
//!
//! * The node hierarchy comes from the SBC's NODEDESC parent links, each node carrying
//!   its rest SRT.
//! * One mesh node holds every drawn shape as a primitive, with model-space vertices from
//!   [`crate::scene::evaluate`] (so envelopes and `posScale` are already applied).
//! * Materials carry the diffuse color, polygon alpha, culling (`polyAttr` bits 6–7),
//!   lighting enable (`KHR_materials_unlit` when all lights are off), wrap/flip modes
//!   from `TexImageParam`, and the bound texture decoded to PNG.
//!
//! Textures are bound by name through the material set's texture→material and
//! palette→material dictionaries, looked up in the file's own `TEX0` or a separate
//! `.nsbtx`. Texture matrices are not applied.
#[allow(unused_imports)]
use crate::prelude::*;
use crate::model::Model;
use crate::scene::{self, Draw, Mat4};
use crate::tex::{TexFormat, TexSet};
use crate::{Error, G3dFile, Result};
use serde_json::{json, Value};
use alloc::collections::BTreeMap;

/// A decoded texture in the glTF document: (texture index, width, height, has alpha,
/// translucent).
type BoundTex = (usize, u32, u32, bool, bool);

/// Result of an export.
#[derive(Debug, Clone)]
pub struct Export {
    /// The `.glb` bytes.
    pub glb: Vec<u8>,
    /// Things approximated or missing (unbound textures, evaluation warnings).
    pub warnings: Vec<String>,
}

#[derive(Default)]
struct Bin {
    data: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Bin {
    fn align(&mut self) {
        while !self.data.len().is_multiple_of(4) {
            self.data.push(0);
        }
    }

    fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        self.align();
        let mut v = json!({"buffer": 0, "byteOffset": self.data.len(), "byteLength": bytes.len()});
        if let Some(t) = target {
            v["target"] = json!(t);
        }
        self.data.extend_from_slice(bytes);
        self.views.push(v);
        self.views.len() - 1
    }

    fn floats(&mut self, vals: &[[f32; 4]], comps: usize, minmax: bool) -> usize {
        let mut b = Vec::with_capacity(vals.len() * comps * 4);
        for v in vals {
            for c in &v[..comps] {
                b.extend_from_slice(&c.to_le_bytes());
            }
        }
        let view = self.view(&b, Some(34962));
        let ty = match comps {
            2 => "VEC2",
            3 => "VEC3",
            _ => "VEC4",
        };
        let mut a =
            json!({"bufferView": view, "componentType": 5126, "count": vals.len(), "type": ty});
        if minmax {
            let mut mn = vec![f32::MAX; comps];
            let mut mx = vec![f32::MIN; comps];
            for v in vals {
                for c in 0..comps {
                    mn[c] = mn[c].min(v[c]);
                    mx[c] = mx[c].max(v[c]);
                }
            }
            a["min"] = json!(mn);
            a["max"] = json!(mx);
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }
}

fn wrap(repeat: bool, flip: bool) -> u32 {
    match (repeat, flip) {
        (true, true) => 33648,
        (true, false) => 10497,
        _ => 33071,
    }
}

fn bgr(c: u16) -> [f64; 3] {
    [
        (c & 31) as f64 / 31.0,
        ((c >> 5) & 31) as f64 / 31.0,
        ((c >> 10) & 31) as f64 / 31.0,
    ]
}

/// Decompose a column-vector affine matrix into glTF TRS (`None` when it has shear or a
/// reflection).
fn decompose(m: &Mat4) -> Option<([f64; 3], [f64; 4], [f64; 3])> {
    let t = [m[0][3], m[1][3], m[2][3]];
    let col = |c: usize| [m[0][c], m[1][c], m[2][c]];
    let len = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let s = [len(col(0)), len(col(1)), len(col(2))];
    if s.iter().any(|&x| x < 1e-9) {
        return None;
    }
    let mut r = [[0.0; 3]; 3];
    for c in 0..3 {
        for row in 0..3 {
            r[row][c] = m[row][c] / s[c];
        }
    }
    let det = r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
        - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
        + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0]);
    // orthonormal check
    for a in 0..3 {
        for b in 0..3 {
            let d: f64 = (0..3).map(|k| r[k][a] * r[k][b]).sum();
            let want = if a == b { 1.0 } else { 0.0 };
            if (d - want).abs() > 2e-3 {
                return None;
            }
        }
    }
    if det < 0.0 {
        return None;
    }
    let tr = r[0][0] + r[1][1] + r[2][2];
    let q = if tr > 0.0 {
        let s4 = (tr + 1.0).sqrt() * 2.0;
        [
            (r[2][1] - r[1][2]) / s4,
            (r[0][2] - r[2][0]) / s4,
            (r[1][0] - r[0][1]) / s4,
            0.25 * s4,
        ]
    } else if r[0][0] > r[1][1] && r[0][0] > r[2][2] {
        let s4 = (1.0 + r[0][0] - r[1][1] - r[2][2]).sqrt() * 2.0;
        [
            0.25 * s4,
            (r[0][1] + r[1][0]) / s4,
            (r[0][2] + r[2][0]) / s4,
            (r[2][1] - r[1][2]) / s4,
        ]
    } else if r[1][1] > r[2][2] {
        let s4 = (1.0 + r[1][1] - r[0][0] - r[2][2]).sqrt() * 2.0;
        [
            (r[0][1] + r[1][0]) / s4,
            0.25 * s4,
            (r[1][2] + r[2][1]) / s4,
            (r[0][2] - r[2][0]) / s4,
        ]
    } else {
        let s4 = (1.0 + r[2][2] - r[0][0] - r[1][1]).sqrt() * 2.0;
        [
            (r[0][2] + r[2][0]) / s4,
            (r[1][2] + r[2][1]) / s4,
            0.25 * s4,
            (r[1][0] - r[0][1]) / s4,
        ]
    };
    let ql = (q.iter().map(|x| x * x).sum::<f64>()).sqrt();
    Some((t, q.map(|x| x / ql), s))
}

fn node_json(name: String, m: &Mat4) -> Value {
    match decompose(m) {
        Some((t, r, s)) => json!({"name": name, "translation": t, "rotation": r, "scale": s}),
        None => {
            let mut v = Vec::with_capacity(16);
            for c in 0..4 {
                v.extend(m.iter().map(|row| row[c]));
            }
            json!({"name": name, "matrix": v})
        }
    }
}

/// How textures are embedded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportOptions {
    /// PNG encoding of embedded textures. The default stores the image data uncompressed
    /// (stored DEFLATE blocks: fast, large); [`ExportOptions::compressed`] uses real
    /// DEFLATE with adaptive scanline filters.
    pub png: formatkit_codec::PngEncodeOptions,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            png: formatkit_codec::PngEncodeOptions::STORED,
        }
    }
}

impl ExportOptions {
    /// Compressed PNG textures at DEFLATE `level` (1–10; 9 is formatkit's default for
    /// compressed output).
    pub fn compressed(level: u8) -> Self {
        Self {
            png: formatkit_codec::PngEncodeOptions {
                compression: formatkit_codec::PngCompression::Deflate {
                    level: level.clamp(1, 10),
                },
                filter: formatkit_codec::PngFilter::Adaptive,
            },
        }
    }
}

/// Export one model. `textures` are searched in order for each bound texture name.
pub fn export_model(model: &Model, name: &str, textures: &[&TexSet]) -> Result<Export> {
    export_model_with(model, name, textures, &ExportOptions::default())
}

/// [`export_model`] with explicit [`ExportOptions`].
pub fn export_model_with(
    model: &Model,
    name: &str,
    textures: &[&TexSet],
    options: &ExportOptions,
) -> Result<Export> {
    let sc = scene::evaluate(model)?;
    let mut warnings: Vec<String> = Vec::new();
    {
        let mut kinds = BTreeMap::new();
        for w in &sc.warnings {
            *kinds.entry(w.kind()).or_insert(0usize) += 1;
        }
        for (k, n) in kinds {
            warnings.push(format!("evaluate: {k} ×{n}"));
        }
    }
    let mut bin = Bin::default();
    let mut images = Vec::new();
    let mut gl_textures = Vec::new();
    let mut samplers = Vec::new();
    let mut tex_cache: BTreeMap<(usize, usize, Option<usize>, u32), BoundTex> = BTreeMap::new();
    let bindings = model.materials.bindings();

    // material → (texture index in glTF, width, height, alpha, translucent)
    let mut mat_tex: Vec<Option<BoundTex>> = Vec::new();
    for (mi, m) in model.materials.materials.iter().enumerate() {
        let (tn, pn) = bindings.get(mi).copied().unwrap_or((None, None));
        let mut bound = None;
        if let Some(tn) = tn {
            match textures
                .iter()
                .enumerate()
                .find_map(|(si, ts)| ts.texture_index(&tn).map(|ti| (si, *ts, ti)))
            {
                Some((si, ts, ti)) => {
                    let pi = match pn {
                        Some(pn) => ts.palette_index(&pn),
                        None => ts.guess_palette(ti),
                    };
                    let p = ts.texture(ti).unwrap();
                    let wrapbits = (m.tex_image_param >> 16) & 0xf;
                    if let Some(&c) = tex_cache.get(&(si, ti, pi, wrapbits)) {
                        bound = Some(c);
                    } else if p.format() != TexFormat::None {
                        match ts.decode(ti, pi) {
                            Ok(d) => {
                                let png = formatkit_codec::encode_rgba_png_with(
                                    &d.image,
                                    256 << 20,
                                    &options.png,
                                )
                                .map_err(|_| Error::invalid("png encode", 0, ti as u64))?;
                                let view = bin.view(&png, None);
                                images.push(json!({"bufferView": view, "mimeType": "image/png", "name": tn.as_str_lossy()}));
                                samplers.push(json!({
                                    "magFilter": 9728, "minFilter": 9728,
                                    "wrapS": wrap(wrapbits & 1 != 0, wrapbits & 4 != 0),
                                    "wrapT": wrap(wrapbits & 2 != 0, wrapbits & 8 != 0),
                                }));
                                gl_textures.push(json!({"source": images.len() - 1, "sampler": samplers.len() - 1}));
                                let c = (
                                    gl_textures.len() - 1,
                                    p.width(),
                                    p.height(),
                                    d.has_alpha,
                                    d.translucent,
                                );
                                tex_cache.insert((si, ti, pi, wrapbits), c);
                                bound = Some(c);
                            }
                            Err(e) => warnings
                                .push(format!("material {mi}: texture {}: {e}", tn.as_str_lossy())),
                        }
                    }
                }
                None => warnings.push(format!(
                    "material {mi}: texture {} not found",
                    tn.as_str_lossy()
                )),
            }
        }
        mat_tex.push(bound);
    }

    // glTF materials, one per (material, uses vertex colors)
    let mut gl_mats = Vec::new();
    let mut mat_map: BTreeMap<(Option<u8>, bool), usize> = BTreeMap::new();
    let mut material_for = |mat: Option<u8>, vcolor: bool, gl_mats: &mut Vec<Value>| -> usize {
        if let Some(&i) = mat_map.get(&(mat, vcolor)) {
            return i;
        }
        let v = match mat.and_then(|m| model.materials.materials.get(m as usize).map(|x| (m, x))) {
            Some((mi, m)) => {
                let d = bgr(m.diffuse());
                let a = m.alpha() as f64 / 31.0;
                let rgb = if vcolor { [1.0, 1.0, 1.0] } else { d };
                let mut pbr = json!({"baseColorFactor": [rgb[0], rgb[1], rgb[2], a], "metallicFactor": 0.0, "roughnessFactor": 1.0});
                let tex = mat_tex.get(mi as usize).copied().flatten();
                if let Some((t, ..)) = tex {
                    pbr["baseColorTexture"] = json!({"index": t});
                }
                let name = model
                    .materials
                    .dict
                    .entries
                    .get(mi as usize)
                    .map(|e| e.name.as_str_lossy())
                    .unwrap_or_default();
                let front = m.poly_attr & 0x80 != 0;
                let back = m.poly_attr & 0x40 != 0;
                let mut j = json!({"name": name, "pbrMetallicRoughness": pbr, "doubleSided": front && back});
                let alpha_mode = match tex {
                    _ if m.alpha() < 31 => "BLEND",
                    Some((_, _, _, _, true)) => "BLEND",
                    Some((_, _, _, true, false)) => "MASK",
                    _ => "OPAQUE",
                };
                j["alphaMode"] = json!(alpha_mode);
                if m.poly_attr & 0xf == 0 {
                    j["extensions"] = json!({"KHR_materials_unlit": {}});
                }
                j
            }
            None => json!({"name": "default", "pbrMetallicRoughness": {"metallicFactor": 0.0}}),
        };
        gl_mats.push(v);
        mat_map.insert((mat, vcolor), gl_mats.len() - 1);
        gl_mats.len() - 1
    };

    let mut prims = Vec::new();
    for d in sc
        .draws
        .iter()
        .filter(|d| d.visible && !d.triangles.is_empty())
    {
        let Draw {
            triangles,
            material,
            ..
        } = d;
        let pos: Vec<[f32; 4]> = triangles
            .iter()
            .map(|v| [v.pos[0] as f32, v.pos[1] as f32, v.pos[2] as f32, 0.0])
            .collect();
        let mut attrs = serde_json::Map::new();
        attrs.insert("POSITION".into(), json!(bin.floats(&pos, 3, true)));
        if triangles.iter().all(|v| v.normal.is_some()) {
            let n: Vec<[f32; 4]> = triangles
                .iter()
                .map(|v| v.normal.unwrap())
                .map(|n| [n[0] as f32, n[1] as f32, n[2] as f32, 0.0])
                .collect();
            attrs.insert("NORMAL".into(), json!(bin.floats(&n, 3, false)));
        }
        let vcolor = triangles.iter().any(|v| v.color.is_some());
        if vcolor {
            let c: Vec<[f32; 4]> = triangles
                .iter()
                .map(|v| v.color.unwrap_or([1.0; 3]))
                .map(|c| [c[0] as f32, c[1] as f32, c[2] as f32, 0.0])
                .collect();
            attrs.insert("COLOR_0".into(), json!(bin.floats(&c, 3, false)));
        }
        let tex = material.and_then(|m| mat_tex.get(m as usize).copied().flatten());
        if let Some((_, w, h, ..)) = tex {
            let uv: Vec<[f32; 4]> = triangles
                .iter()
                .map(|v| v.uv.unwrap_or([0.0; 2]))
                .map(|t| [(t[0] / w as f64) as f32, (t[1] / h as f64) as f32, 0.0, 0.0])
                .collect();
            attrs.insert("TEXCOORD_0".into(), json!(bin.floats(&uv, 2, false)));
        }
        let mi = material_for(*material, vcolor, &mut gl_mats);
        prims.push(json!({"attributes": attrs, "material": mi, "mode": 4}));
    }

    // node hierarchy
    let nn = model.nodes.nodes.len();
    let mut nodes: Vec<Value> = (0..nn)
        .map(|i| {
            let name = model
                .nodes
                .dict
                .entries
                .get(i)
                .map(|e| e.name.as_str_lossy())
                .unwrap_or_default();
            node_json(name, &scene::node_local(model, i))
        })
        .collect();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); nn];
    let mut roots = Vec::new();
    for i in 0..nn {
        match sc.node_parent[i] {
            Some(p) if (p as usize) < nn && p as usize != i => children[p as usize].push(i),
            _ => roots.push(i),
        }
    }
    for (i, c) in children.into_iter().enumerate() {
        if !c.is_empty() {
            nodes[i]["children"] = json!(c);
        }
    }
    let mut scene_nodes: Vec<usize> = roots;
    let mut meshes = Vec::new();
    if !prims.is_empty() {
        meshes.push(json!({"name": name, "primitives": prims}));
        nodes.push(json!({"name": format!("{name}_mesh"), "mesh": 0}));
        scene_nodes.push(nodes.len() - 1);
    }
    bin.align();
    let mut doc = json!({
        "asset": {"version": "2.0", "generator": "nds-g3d"},
        "scene": 0,
        "scenes": [{"name": name, "nodes": scene_nodes}],
        "nodes": nodes,
    });
    let unlit = gl_mats.iter().any(|m| m.get("extensions").is_some());
    if unlit {
        doc["extensionsUsed"] = json!(["KHR_materials_unlit"]);
    }
    if !meshes.is_empty() {
        doc["meshes"] = json!(meshes);
    }
    if !gl_mats.is_empty() {
        doc["materials"] = json!(gl_mats);
    }
    if !images.is_empty() {
        doc["images"] = json!(images);
        doc["textures"] = json!(gl_textures);
        doc["samplers"] = json!(samplers);
    }
    if !bin.views.is_empty() {
        doc["buffers"] = json!([{"byteLength": bin.data.len()}]);
        doc["bufferViews"] = json!(bin.views);
    }
    if !bin.accessors.is_empty() {
        doc["accessors"] = json!(bin.accessors);
    }
    Ok(Export {
        glb: glb(&doc, &bin.data),
        warnings,
    })
}

/// Pack a JSON document and binary buffer into a `.glb`.
pub fn glb(doc: &Value, bin: &[u8]) -> Vec<u8> {
    let j = serde_json::to_vec(doc).unwrap();
    formatkit_gltf::write_glb(&j, (!bin.is_empty()).then_some(bin)).expect("GLB size fits in u32")
}

/// Export model `index` of a `.nsbmd`, binding textures from the file's own `TEX0` or,
/// failing that, from `external` (a separate `.nsbtx`).
pub fn export_file(file: &G3dFile, external: Option<&TexSet>, index: usize) -> Result<Export> {
    export_file_with(file, external, index, &ExportOptions::default())
}

/// [`export_file`] with explicit [`ExportOptions`].
pub fn export_file_with(
    file: &G3dFile,
    external: Option<&TexSet>,
    index: usize,
    options: &ExportOptions,
) -> Result<Export> {
    let ms = file.models().ok_or(Error::invalid("no MDL0 block", 0, 0))?;
    let m = ms
        .models
        .get(index)
        .ok_or(Error::invalid("model index", 0, index as u64))?;
    let name = ms
        .dict
        .entries
        .get(index)
        .map(|e| e.name.as_str_lossy())
        .unwrap_or_default();
    let sets: Vec<&TexSet> = file.textures().into_iter().chain(external).collect();
    export_model_with(m, &name, &sets, options)
}
