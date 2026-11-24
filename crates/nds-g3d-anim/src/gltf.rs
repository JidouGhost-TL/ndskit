//! glTF 2.0 export of joint animations: one glTF animation per `JntAnm`, with
//! translation / rotation / scale channels sampled on every frame (LINEAR samplers).
//!
//! The joint hierarchy, names and rest pose live in the model (`.nsbmd`), not in the
//! animation. Without a model the export targets a flat list of placeholder nodes, one per
//! model node ID (`NNS_G3D_JNTANM_SRTINFO_NODE_MASK`), and leaves out channels whose tag
//! says "use the model's value" (`BASE_T/R/S`). With a model ([`GltfOptions::from_model`],
//! via `nds-g3d`) nodes get their names, hierarchy and rest TRS, `BASE_*` tracks sample
//! the rest pose, and [`animate_model_glb`] adds the animations to the model's own glTF
//! export (`nds_g3d::gltf`), whose node `i` is model node `i`. The model's scaling rule
//! (Maya segment-scale compensation, SOFTIMAGE classic scaling) is not applied.
//!
//! G3D matrices use the row-vector convention (`v' = v * M`, NitroSDK `MTX_MultVec33`),
//! so the glTF (column-vector) rotation is `M` transposed. Frame times are
//! `frame / fps`; the documents fix no playback rate, so `fps` defaults to 60
//! (one animation frame per display frame).

use serde_json::{json, Value};

use crate::bca::{JntAnm, Nsbca, Source};
use crate::frame::fx;

/// A node's rest pose in glTF terms, used for `BASE_*` tracks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RestPose {
    pub translation: [f64; 3],
    /// `[x, y, z, w]`.
    pub rotation: [f64; 4],
    pub scale: [f64; 3],
}

/// Export options.
#[derive(Debug, Clone, PartialEq)]
pub struct GltfOptions {
    /// Frames per second for the time axis.
    pub fps: f64,
    /// Node names by node ID (placeholders `node<N>` otherwise).
    pub node_names: Option<Vec<String>>,
    /// Rest poses by node ID, to sample `BASE_*` tracks.
    pub rest: Option<Vec<RestPose>>,
    /// Parent node ID of each node (`None` for roots); a flat list otherwise.
    pub parents: Option<Vec<Option<usize>>>,
}

impl Default for GltfOptions {
    fn default() -> Self {
        Self {
            fps: 60.0,
            node_names: None,
            rest: None,
            parents: None,
        }
    }
}

impl GltfOptions {
    /// Names, rest poses and hierarchy from a model (`NNSG3dResNodeData`, NODEDESC parent
    /// links).
    pub fn from_model(model: &nds_g3d::Model) -> Self {
        let nodes = &model.nodes;
        let node_names = (0..nodes.nodes.len())
            .map(|i| {
                nodes
                    .dict
                    .entries
                    .get(i)
                    .map_or_else(|| format!("node{i}"), |e| e.name.as_str_lossy())
            })
            .collect();
        let rest = nodes
            .nodes
            .iter()
            .map(|n| {
                let r = n.rotation();
                let mut m = [0i32; 9];
                for (k, v) in m.iter_mut().enumerate() {
                    *v = (r[k / 3][k % 3] * 4096.0).round() as i32;
                }
                RestPose {
                    translation: n.translation(),
                    rotation: quaternion(&m).0,
                    scale: n.scale(),
                }
            })
            .collect();
        let parents = nds_g3d::scene::evaluate(model).ok().map(|sc| {
            sc.node_parent
                .iter()
                .enumerate()
                .map(|(i, p)| p.map(|p| p as usize).filter(|&p| p != i))
                .collect()
        });
        Self {
            fps: 60.0,
            node_names: Some(node_names),
            rest: Some(rest),
            parents,
        }
    }
}

/// Statistics of one export.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GltfStats {
    pub animations: usize,
    pub channels: usize,
    /// Rotation samples whose matrix has a negative determinant (a reflection, which a
    /// glTF rotation cannot hold; exported as the rotation of the negated matrix).
    pub reflections: usize,
    /// `BASE_*` tracks left out for lack of a rest pose.
    pub base_tracks_skipped: usize,
}

/// Rotation quaternion `[x, y, z, w]` of a G3D (row-vector) fx matrix.
pub fn quaternion(m: &[i32; 9]) -> ([f64; 4], bool) {
    // Column-vector rotation R = M^T: R[r][c] = M[c][r].
    let g = |r: usize, c: usize| fx(m[c * 3 + r]);
    let mut r = [[0.0; 3]; 3];
    for (i, row) in r.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = g(i, j);
        }
    }
    let det = r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
        - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
        + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0]);
    let reflected = det < 0.0;
    if reflected {
        for row in r.iter_mut() {
            for v in row.iter_mut() {
                *v = -*v;
            }
        }
    }
    let tr = r[0][0] + r[1][1] + r[2][2];
    let q = if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        [
            (r[2][1] - r[1][2]) / s,
            (r[0][2] - r[2][0]) / s,
            (r[1][0] - r[0][1]) / s,
            0.25 * s,
        ]
    } else if r[0][0] > r[1][1] && r[0][0] > r[2][2] {
        let s = (1.0 + r[0][0] - r[1][1] - r[2][2]).max(0.0).sqrt() * 2.0;
        [
            0.25 * s,
            (r[0][1] + r[1][0]) / s,
            (r[0][2] + r[2][0]) / s,
            (r[2][1] - r[1][2]) / s,
        ]
    } else if r[1][1] > r[2][2] {
        let s = (1.0 + r[1][1] - r[0][0] - r[2][2]).max(0.0).sqrt() * 2.0;
        [
            (r[0][1] + r[1][0]) / s,
            0.25 * s,
            (r[1][2] + r[2][1]) / s,
            (r[0][2] - r[2][0]) / s,
        ]
    } else {
        let s = (1.0 + r[2][2] - r[0][0] - r[1][1]).max(0.0).sqrt() * 2.0;
        [
            (r[0][2] + r[2][0]) / s,
            (r[1][2] + r[2][1]) / s,
            0.25 * s,
            (r[1][0] - r[0][1]) / s,
        ]
    };
    let n = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !n.is_finite() || n == 0.0 {
        return ([0.0, 0.0, 0.0, 1.0], reflected);
    }
    (q.map(|v| v / n), reflected)
}

struct Builder {
    buf: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Builder {
    fn accessor(&mut self, data: &[f32], ty: &str, comps: usize, minmax: bool) -> usize {
        while !self.buf.len().is_multiple_of(4) {
            self.buf.push(0);
        }
        let off = self.buf.len();
        for v in data {
            self.buf.extend_from_slice(&v.to_le_bytes());
        }
        self.views.push(json!({
            "buffer": 0, "byteOffset": off, "byteLength": data.len() * 4,
        }));
        let mut acc = json!({
            "bufferView": self.views.len() - 1,
            "componentType": 5126,
            "count": data.len() / comps,
            "type": ty,
        });
        if minmax {
            let min = data.iter().copied().fold(f32::INFINITY, f32::min);
            let max = data.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            acc["min"] = json!([min]);
            acc["max"] = json!([max]);
        }
        self.accessors.push(acc);
        self.accessors.len() - 1
    }
}

fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        s.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    s
}

fn channels_for(
    anim: &JntAnm,
    b: &mut Builder,
    opts: &GltfOptions,
    stats: &mut GltfStats,
    time: usize,
) -> (Vec<Value>, Vec<Value>) {
    let nf = anim.num_frame as u32;
    let mut samplers = Vec::new();
    let mut channels = Vec::new();
    let mut add =
        |b: &mut Builder, node: usize, path: &str, data: Vec<f32>, ty: &str, comps: usize| {
            let out = b.accessor(&data, ty, comps, false);
            samplers.push(json!({"input": time, "output": out, "interpolation": "LINEAR"}));
            channels.push(
                json!({"sampler": samplers.len() - 1, "target": {"node": node, "path": path}}),
            );
        };
    for (i, tag) in anim.tags.iter().enumerate() {
        let node = tag.node_id() as usize;
        let rest = opts.rest.as_ref().and_then(|r| r.get(node));
        let poses: Vec<_> = (0..nf).map(|f| anim.sample(i, f)).collect();

        match (tag.trans_source(), rest) {
            (Source::Base, None) => stats.base_tracks_skipped += 1,
            (src, rest) => {
                let data: Vec<f32> = poses
                    .iter()
                    .flat_map(|p| match (src, p.trans) {
                        (Source::Base, _) => rest.unwrap().translation.map(|v| v as f32),
                        (_, Some(t)) => t.map(|v| fx(v) as f32),
                        (_, None) => [0.0; 3],
                    })
                    .collect();
                add(b, node, "translation", data, "VEC3", 3);
            }
        }
        match (tag.rot_source(), rest) {
            (Source::Base, None) => stats.base_tracks_skipped += 1,
            (src, rest) => {
                let mut prev = [0.0, 0.0, 0.0, 1.0];
                let mut data = Vec::with_capacity(poses.len() * 4);
                for p in &poses {
                    let mut q = match (src, p.rot) {
                        (Source::Base, _) => rest.unwrap().rotation,
                        (_, Some(m)) => {
                            let (q, refl) = quaternion(&m);
                            stats.reflections += refl as usize;
                            q
                        }
                        (_, None) => [0.0, 0.0, 0.0, 1.0],
                    };
                    let dot: f64 = q.iter().zip(&prev).map(|(a, b)| a * b).sum();
                    if dot < 0.0 {
                        q = q.map(|v| -v);
                    }
                    prev = q;
                    data.extend(q.map(|v| v as f32));
                }
                add(b, node, "rotation", data, "VEC4", 4);
            }
        }
        match (tag.scale_source(), rest) {
            (Source::Base, None) => stats.base_tracks_skipped += 1,
            (src, rest) => {
                let data: Vec<f32> = poses
                    .iter()
                    .flat_map(|p| match (src, p.scale) {
                        (Source::Base, _) => rest.unwrap().scale.map(|v| v as f32),
                        (_, Some(s)) => s.map(|v| fx(v) as f32),
                        (_, None) => [1.0; 3],
                    })
                    .collect();
                add(b, node, "scale", data, "VEC3", 3);
            }
        }
    }
    (samplers, channels)
}

/// Animations, accessors and buffer views for `file`, plus the node count they target.
struct Parts {
    nodes: usize,
    animations: Vec<Value>,
    b: Builder,
    stats: GltfStats,
}

fn parts(file: &Nsbca, opts: &GltfOptions) -> Parts {
    let mut stats = GltfStats::default();
    let nodes = file
        .anims
        .iter()
        .flat_map(|a| a.tags.iter().map(|t| t.node_id() as usize + 1))
        .max()
        .unwrap_or(0)
        .max(opts.node_names.as_ref().map_or(0, Vec::len));
    let mut b = Builder {
        buf: Vec::new(),
        views: Vec::new(),
        accessors: Vec::new(),
    };
    let mut animations = Vec::new();
    for ((name, _), anim) in file.dict.entries.iter().zip(&file.anims) {
        if anim.num_frame == 0 {
            continue;
        }
        let times: Vec<f32> = (0..anim.num_frame as u32)
            .map(|f| (f as f64 / opts.fps) as f32)
            .collect();
        let time = b.accessor(&times, "SCALAR", 1, true);
        let (samplers, channels) = channels_for(anim, &mut b, opts, &mut stats, time);
        if channels.is_empty() {
            continue;
        }
        stats.channels += channels.len();
        animations.push(json!({
            "name": name.as_str_lossy(),
            "samplers": samplers,
            "channels": channels,
        }));
    }
    stats.animations = animations.len();
    Parts {
        nodes,
        animations,
        b,
        stats,
    }
}

fn trs(node: &mut Value, rest: &RestPose) {
    node["translation"] = json!(rest.translation);
    node["rotation"] = json!(rest.rotation);
    node["scale"] = json!(rest.scale);
}

/// Export every joint animation of `file` as a self-contained glTF 2.0 document (JSON with
/// an embedded base64 buffer).
pub fn nsbca_to_gltf(file: &Nsbca, opts: &GltfOptions) -> (Value, GltfStats) {
    let Parts {
        nodes: max_node,
        animations,
        b,
        stats,
    } = parts(file, opts);
    let mut nodes: Vec<Value> = (0..max_node)
        .map(|i| {
            let name = opts
                .node_names
                .as_ref()
                .and_then(|n| n.get(i).cloned())
                .unwrap_or_else(|| format!("node{i}"));
            let mut n = json!({ "name": name });
            if let Some(r) = opts.rest.as_ref().and_then(|r| r.get(i)) {
                trs(&mut n, r);
            }
            n
        })
        .collect();
    let mut roots = Vec::new();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); max_node];
    for i in 0..max_node {
        match opts
            .parents
            .as_ref()
            .and_then(|p| p.get(i).copied().flatten())
        {
            Some(p) if p < max_node => children[p].push(i),
            _ => roots.push(i),
        }
    }
    for (i, c) in children.into_iter().enumerate() {
        if !c.is_empty() {
            nodes[i]["children"] = json!(c);
        }
    }
    let mut doc = json!({
        "asset": { "version": "2.0", "generator": "ndskit nds-g3d-anim" },
        "scene": 0,
        "scenes": [ { "nodes": roots } ],
        "nodes": nodes,
    });
    if !animations.is_empty() {
        doc["animations"] = json!(animations);
        doc["accessors"] = json!(b.accessors);
        doc["bufferViews"] = json!(b.views);
        doc["buffers"] = json!([{
            "byteLength": b.buf.len(),
            "uri": format!("data:application/octet-stream;base64,{}", base64(&b.buf)),
        }]);
    }
    (doc, stats)
}

/// Add the joint animations of `file` to a model `.glb` from `nds_g3d::gltf`, whose node
/// `i` is model node `i`. Animated nodes switch from `matrix` to the rest TRS of `opts`
/// (glTF forbids `matrix` on animated nodes), so `opts` should come from
/// [`GltfOptions::from_model`] for the same model.
pub fn animate_model_glb(
    model_glb: &[u8],
    file: &Nsbca,
    opts: &GltfOptions,
) -> Result<(Vec<u8>, GltfStats), String> {
    let u32_at = |o: usize| -> Result<u32, String> {
        model_glb
            .get(o..o + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| "truncated glb".to_string())
    };
    if model_glb.get(..4) != Some(b"glTF") || u32_at(4)? != 2 {
        return Err("not a glTF 2.0 binary".into());
    }
    let jlen = u32_at(12)? as usize;
    if model_glb.get(16..20) != Some(b"JSON") {
        return Err("first glb chunk is not JSON".into());
    }
    let jend = 20usize
        .checked_add(jlen)
        .filter(|&e| e <= model_glb.len())
        .ok_or("truncated glb")?;
    let mut doc: Value = serde_json::from_slice(&model_glb[20..jend]).map_err(|e| e.to_string())?;
    let mut bin = Vec::new();
    if jend + 8 <= model_glb.len() {
        let blen = u32_at(jend)? as usize;
        if model_glb.get(jend + 4..jend + 8) != Some(b"BIN\0") {
            return Err("second glb chunk is not BIN".into());
        }
        bin = model_glb
            .get(jend + 8..jend + 8 + blen)
            .ok_or("truncated glb")?
            .to_vec();
    }
    let Parts {
        nodes: max_node,
        mut animations,
        b,
        stats,
    } = parts(file, opts);
    let model_nodes = doc["nodes"].as_array().map_or(0, Vec::len);
    if max_node > model_nodes {
        return Err(format!(
            "animation targets {max_node} nodes, model has {model_nodes}"
        ));
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let (view_base, acc_base, byte_base) = (
        doc["bufferViews"].as_array().map_or(0, Vec::len),
        doc["accessors"].as_array().map_or(0, Vec::len),
        bin.len(),
    );
    bin.extend_from_slice(&b.buf);
    let mut views = b.views;
    for v in &mut views {
        v["byteOffset"] = json!(v["byteOffset"].as_u64().unwrap_or(0) as usize + byte_base);
    }
    let mut accessors = b.accessors;
    for a in &mut accessors {
        a["bufferView"] = json!(a["bufferView"].as_u64().unwrap_or(0) as usize + view_base);
    }
    for an in &mut animations {
        for s in an["samplers"].as_array_mut().into_iter().flatten() {
            for k in ["input", "output"] {
                s[k] = json!(s[k].as_u64().unwrap_or(0) as usize + acc_base);
            }
        }
    }
    let push = |doc: &mut Value, key: &str, items: Vec<Value>| {
        if !doc[key].is_array() {
            doc[key] = json!([]);
        }
        doc[key].as_array_mut().unwrap().extend(items);
    };
    push(&mut doc, "bufferViews", views);
    push(&mut doc, "accessors", accessors);
    push(&mut doc, "animations", animations);
    if let Some(rest) = &opts.rest {
        for (i, r) in rest.iter().enumerate().take(model_nodes) {
            let n = &mut doc["nodes"][i];
            if let Some(o) = n.as_object_mut() {
                o.remove("matrix");
            }
            trs(n, r);
        }
    }
    if !doc["buffers"].is_array() || doc["buffers"].as_array().unwrap().is_empty() {
        doc["buffers"] = json!([{}]);
    }
    doc["buffers"][0]["byteLength"] = json!(bin.len());
    Ok((nds_g3d::gltf::glb(&doc, &bin), stats))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_and_quarter_turn() {
        let (q, r) = quaternion(&[4096, 0, 0, 0, 4096, 0, 0, 0, 4096]);
        assert!(!r);
        assert!((q[3] - 1.0).abs() < 1e-9);
        // Row-vector rotation of +90 degrees about Z: x axis maps to y.
        // v * M with M rows (0 1 0), (-1 0 0), (0 0 1).
        let (q, _) = quaternion(&[0, 4096, 0, -4096, 0, 0, 0, 0, 4096]);
        let h = std::f64::consts::FRAC_1_SQRT_2;
        assert!((q[2] - h).abs() < 1e-9 && (q[3] - h).abs() < 1e-9, "{q:?}");
    }

    #[test]
    fn base64_padding() {
        assert_eq!(base64(b"abcd"), "YWJjZA==");
        assert_eq!(base64(b"abc"), "YWJj");
    }
}
