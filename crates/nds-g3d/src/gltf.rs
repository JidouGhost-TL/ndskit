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
use alloc::collections::BTreeMap;
use formatkit_gltf::{
    mat4_from_trs, mat4_to_trs, AlphaMode, DegenerateColumnScale, GltfBuilder, MagFilter, Material,
    MaterialId, Mesh, MeshPrimitive, MinFilter, Node, NodeId, NodeTransform, PrimitiveMode,
    Sampler, TextureId, VertexColors, WrapMode,
};
use serde_json::Value;

/// A decoded texture in the glTF document: (texture handle, width, height, has alpha,
/// translucent).
type BoundTex = (TextureId, u32, u32, bool, bool);

/// Result of an export.
#[derive(Debug, Clone)]
pub struct Export {
    /// The `.glb` bytes.
    pub glb: Vec<u8>,
    /// Things approximated or missing (unbound textures, evaluation warnings).
    pub warnings: Vec<String>,
}

fn wrap(repeat: bool, flip: bool) -> WrapMode {
    match (repeat, flip) {
        (true, true) => WrapMode::MirroredRepeat,
        (true, false) => WrapMode::Repeat,
        _ => WrapMode::ClampToEdge,
    }
}

fn bgr(c: u16) -> [f32; 3] {
    [
        (c & 31) as f32 / 31.0,
        ((c >> 5) & 31) as f32 / 31.0,
        ((c >> 10) & 31) as f32 / 31.0,
    ]
}

fn mat4_to_col_major(m: &Mat4) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for c in 0..4 {
        for r in 0..4 {
            out[c * 4 + r] = m[r][c] as f32;
        }
    }
    out
}

fn add_transform_node(builder: &mut GltfBuilder, name: String, m: &Mat4) -> NodeId {
    let col = mat4_to_col_major(m);
    let (t, r, s) = mat4_to_trs(&col, DegenerateColumnScale::PreserveExactZero);
    let pure_trs = s.iter().all(|&x| x >= 1e-9)
        && mat4_from_trs(t, r, s)
            .iter()
            .zip(col.iter())
            .all(|(a, b)| (a - b).abs() <= 2e-3);
    if pure_trs {
        if let Ok(idx) = builder.add_node(Node {
            name: Some(name.clone()),
            transform: NodeTransform::Trs {
                translation: t,
                rotation: r,
                scale: s,
            },
            ..Node::default()
        }) {
            return idx;
        }
    }
    builder
        .add_node(Node {
            name: Some(name.clone()),
            transform: NodeTransform::Matrix(col),
            ..Node::default()
        })
        .unwrap_or_else(|_| {
            builder
                .add_node(Node {
                    name: Some(name),
                    ..Node::default()
                })
                .expect("identity node is always valid")
        })
}

/// How textures are embedded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportOptions {
    /// PNG encoding of embedded textures. The default stores the image data uncompressed
    /// (stored DEFLATE blocks: fast, large); [`ExportOptions::compressed`] uses real
    /// DEFLATE with adaptive scanline filters.
    pub png: formatkit_image::PngEncodeOptions,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            png: formatkit_image::PngEncodeOptions::STORED,
        }
    }
}

impl ExportOptions {
    /// Compressed PNG textures at DEFLATE `level` (1–10; 9 is formatkit's default for
    /// compressed output).
    pub fn compressed(level: u8) -> Self {
        Self {
            png: formatkit_image::PngEncodeOptions::default()
                .with_compression(formatkit_image::PngCompression::Deflate {
                    level: level.clamp(1, 10),
                })
                .with_filter(formatkit_image::PngFilter::Adaptive),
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
    let mut builder = GltfBuilder::new();
    builder.set_generator("nds-g3d");
    builder.set_scene_name(name);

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
                                let img_idx = builder
                                    .add_png_image(&d.image, options.png, 256 << 20)
                                    .map_err(|_| Error::invalid("png encode", 0, ti as u64))?;
                                let sampler_idx = builder.add_sampler(Sampler {
                                    mag_filter: Some(MagFilter::Nearest),
                                    min_filter: Some(MinFilter::Nearest),
                                    wrap_s: wrap(wrapbits & 1 != 0, wrapbits & 4 != 0),
                                    wrap_t: wrap(wrapbits & 2 != 0, wrapbits & 8 != 0),
                                });
                                let tex_idx = builder
                                    .add_texture(img_idx, Some(sampler_idx))
                                    .map_err(|_| Error::invalid("gltf texture", 0, ti as u64))?;
                                let c = (tex_idx, p.width(), p.height(), d.has_alpha, d.translucent);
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
    let mut mat_map: BTreeMap<(Option<u8>, bool), MaterialId> = BTreeMap::new();
    let mut material_for =
        |mat: Option<u8>, vcolor: bool, builder: &mut GltfBuilder| -> Result<MaterialId> {
            if let Some(&i) = mat_map.get(&(mat, vcolor)) {
                return Ok(i);
            }
            let idx = match mat
                .and_then(|m| model.materials.materials.get(m as usize).map(|x| (m, x)))
            {
                Some((mi, m)) => {
                    let d = bgr(m.diffuse());
                    let a = m.alpha() as f32 / 31.0;
                    let rgb = if vcolor { [1.0, 1.0, 1.0] } else { d };
                    let tex = mat_tex.get(mi as usize).copied().flatten();
                    let mat_name = model
                        .materials
                        .dict
                        .entries
                        .get(mi as usize)
                        .map(|e| e.name.as_str_lossy())
                        .unwrap_or_default();
                    let front = m.poly_attr & 0x80 != 0;
                    let back = m.poly_attr & 0x40 != 0;
                    let alpha_mode = match tex {
                        _ if m.alpha() < 31 => AlphaMode::Blend,
                        Some((_, _, _, _, true)) => AlphaMode::Blend,
                        Some((_, _, _, true, false)) => AlphaMode::Mask { cutoff: 0.5 },
                        _ => AlphaMode::Opaque,
                    };
                    builder
                        .add_material(Material {
                            name: Some(mat_name),
                            base_color_factor: [rgb[0], rgb[1], rgb[2], a],
                            base_color_texture: tex.map(|(t, ..)| t),
                            metallic_factor: 0.0,
                            roughness_factor: 1.0,
                            alpha_mode,
                            double_sided: front && back,
                            unlit: m.poly_attr & 0xf == 0,
                        })
                        .map_err(|_| Error::invalid("gltf material", 0, u64::from(mi)))?
                }
                None => builder
                    .add_material(Material {
                        name: Some("default".into()),
                        ..Material::default()
                    })
                    .map_err(|_| Error::invalid("gltf default material", 0, 0))?,
            };
            mat_map.insert((mat, vcolor), idx);
            Ok(idx)
        };

    let mut prims: Vec<MeshPrimitive> = Vec::new();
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
        let positions: Vec<[f32; 3]> = triangles
            .iter()
            .map(|v| [v.pos[0] as f32, v.pos[1] as f32, v.pos[2] as f32])
            .collect();
        let normals: Vec<[f32; 3]> = if triangles.iter().all(|v| v.normal.is_some()) {
            triangles
                .iter()
                .map(|v| {
                    let n = v.normal.unwrap();
                    [n[0] as f32, n[1] as f32, n[2] as f32]
                })
                .collect()
        } else {
            Vec::new()
        };
        let vcolor = triangles.iter().any(|v| v.color.is_some());
        let colors_rgb = vcolor.then(|| {
            triangles
                .iter()
                .map(|v| {
                    let c = v.color.unwrap_or([1.0; 3]);
                    [c[0] as f32, c[1] as f32, c[2] as f32]
                })
                .collect()
        });
        let tex = material.and_then(|m| mat_tex.get(m as usize).copied().flatten());
        let uvs = tex.map(|(_, w, h, ..)| {
            triangles
                .iter()
                .map(|v| {
                    let t = v.uv.unwrap_or([0.0; 2]);
                    [(t[0] / w as f64) as f32, (t[1] / h as f64) as f32]
                })
                .collect()
        });
        let mi = material_for(*material, vcolor, &mut builder)?;
        let indices: Vec<u32> = (0..positions.len() as u32).collect();
        prims.push(MeshPrimitive {
            material: Some(mi),
            mode: PrimitiveMode::Triangles,
            positions,
            normals: (!normals.is_empty()).then_some(normals),
            texcoords_0: uvs,
            colors_0: colors_rgb.map(VertexColors::Rgb),
            indices: Some(indices),
            ..MeshPrimitive::default()
        });
    }

    // node hierarchy
    let nn = model.nodes.nodes.len();
    let mut node_ids = Vec::with_capacity(nn);
    for i in 0..nn {
        let node_name = model
            .nodes
            .dict
            .entries
            .get(i)
            .map(|e| e.name.as_str_lossy())
            .unwrap_or_default();
        node_ids.push(add_transform_node(
            &mut builder,
            node_name,
            &scene::node_local(model, i),
        ));
    }
    let mut scene_nodes = Vec::new();
    for i in 0..nn {
        match sc.node_parent[i] {
            Some(p) if (p as usize) < nn && p as usize != i => {
                if builder.add_child(node_ids[p as usize], node_ids[i]).is_err() {
                    scene_nodes.push(node_ids[i]);
                }
            }
            _ => scene_nodes.push(node_ids[i]),
        }
    }
    if !prims.is_empty() {
        let mesh_idx = builder
            .add_mesh(Mesh {
                name: Some(name.into()),
                primitives: prims,
            })
            .map_err(|_| Error::invalid("gltf mesh", 0, 0))?;
        let mesh_node = builder
            .add_node(Node {
                name: Some(format!("{name}_mesh")),
                mesh: Some(mesh_idx),
                ..Node::default()
            })
            .map_err(|_| Error::invalid("gltf mesh node", 0, 0))?;
        scene_nodes.push(mesh_node);
    }
    let glb = builder
        .try_finish_glb(&scene_nodes)
        .map_err(|_| Error::invalid("glb finish", 0, 0))?;
    Ok(Export { glb, warnings })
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
