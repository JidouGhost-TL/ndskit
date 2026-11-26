//! Display lists to glTF binaries.
//!
//! A small geometry-engine interpreter over [`nds_g3d::gx`] commands: the position
//! matrix (scale, translate, multiply, load, push/pop/store/restore), vertex color,
//! normal, texture coordinates and the vertex commands, with primitives expanded to
//! triangle lists. Texture coordinates (in texels) are divided by the bound texture's
//! size.
#[allow(unused_imports)]
use crate::prelude::*;
use formatkit_core::Image;
use nds_g3d::gx::{GeCmd, Primitive};
use nds_g3d::scene::{from_rowvec43, mul, transform_dir, transform_point, Mat4, IDENTITY};
use serde_json::{json, Value};

/// A texture bound to a part.
pub struct Bound {
    pub image: Image,
    /// TEXIMAGE_PARAM flags: repeat S/T (bits 16, 17), flip S/T (18, 19).
    pub param: u32,
    pub has_alpha: bool,
}

/// One drawable: commands plus an optional texture and material color.
pub struct Part {
    pub name: String,
    pub commands: Vec<GeCmd>,
    pub texture: Option<Bound>,
    /// BGR555 material color used when the list sets no vertex colors.
    pub color: Option<u16>,
}

#[derive(Clone, Copy)]
struct V {
    pos: [f64; 3],
    normal: Option<[f64; 3]>,
    color: Option<[f64; 3]>,
    uv: Option<[f64; 2]>,
}

fn bgr(c: u16) -> [f64; 3] {
    [
        (c & 31) as f64 / 31.0,
        ((c >> 5) & 31) as f64 / 31.0,
        ((c >> 10) & 31) as f64 / 31.0,
    ]
}

fn fx(v: i32) -> f64 {
    v as f64 / 4096.0
}

struct Gx {
    cur: Mat4,
    push: Vec<Mat4>,
    store: [Option<Mat4>; 32],
    mode: u32,
    color: Option<[f64; 3]>,
    normal: Option<[f64; 3]>,
    uv: Option<[f64; 2]>,
    last: [i16; 3],
    prim: Option<Primitive>,
    strip: Vec<V>,
    out: Vec<V>,
    warn: Vec<String>,
}

impl Gx {
    fn flush(&mut self) {
        let v = core::mem::take(&mut self.strip);
        let out = &mut self.out;
        match self.prim {
            Some(Primitive::Triangles) => {
                for t in v.chunks_exact(3) {
                    out.extend_from_slice(t)
                }
            }
            Some(Primitive::Quads) => {
                for q in v.chunks_exact(4) {
                    out.extend_from_slice(&[q[0], q[1], q[2], q[0], q[2], q[3]])
                }
            }
            Some(Primitive::TriangleStrip) => {
                for i in 0..v.len().saturating_sub(2) {
                    if i % 2 == 0 {
                        out.extend_from_slice(&[v[i], v[i + 1], v[i + 2]])
                    } else {
                        out.extend_from_slice(&[v[i + 1], v[i], v[i + 2]])
                    }
                }
            }
            Some(Primitive::QuadStrip) => {
                let mut i = 0;
                while i + 3 < v.len() {
                    let (a, b, c, d) = (v[i], v[i + 1], v[i + 3], v[i + 2]);
                    out.extend_from_slice(&[a, b, c, a, c, d]);
                    i += 2;
                }
            }
            None => {}
        }
    }

    fn positional(&self) -> bool {
        self.mode == 1 || self.mode == 2
    }

    fn apply(&mut self, m: Mat4) {
        if self.positional() {
            self.cur = mul(&self.cur, &m)
        }
    }

    fn load(&mut self, m: Mat4) {
        if self.positional() {
            self.cur = m
        }
    }

    fn vertex(&mut self, raw: [i16; 3]) {
        self.last = raw;
        if self.prim.is_none() {
            self.warn.push("vertex outside BEGIN_VTXS".to_string());
            return;
        }
        let p = raw.map(|x| x as f64 / 4096.0);
        self.strip.push(V {
            pos: transform_point(&self.cur, p),
            normal: self.normal.map(|n| transform_dir(&self.cur, n)),
            color: self.color,
            uv: self.uv,
        });
    }

    fn cmd(&mut self, c: &GeCmd) {
        let l = self.last;
        match c {
            GeCmd::MatrixMode(m) => self.mode = *m,
            GeCmd::PushMatrix => self.push.push(self.cur),
            GeCmd::PopMatrix(n) => {
                for _ in 0..(*n).max(0) {
                    if let Some(m) = self.push.pop() {
                        self.cur = m
                    }
                }
            }
            GeCmd::StoreMatrix(i) => self.store[*i as usize & 31] = Some(self.cur),
            GeCmd::RestoreMatrix(i) => match self.store[*i as usize & 31] {
                Some(m) => self.cur = m,
                None => self.warn.push(format!("restore of empty matrix slot {i}")),
            },
            GeCmd::Identity => self.load(IDENTITY),
            GeCmd::LoadMatrix44(m) => self.load(rowvec(m, 4)),
            GeCmd::LoadMatrix43(m) => self.load(from_rowvec43(&m.map(fx))),
            GeCmd::MultMatrix44(m) => self.apply(rowvec(m, 4)),
            GeCmd::MultMatrix43(m) => self.apply(from_rowvec43(&m.map(fx))),
            GeCmd::MultMatrix33(m) => self.apply(rowvec(m, 3)),
            GeCmd::Scale(s) => {
                let mut m = IDENTITY;
                for i in 0..3 {
                    m[i][i] = fx(s[i]);
                }
                self.apply(m)
            }
            GeCmd::Translate(t) => {
                let mut m = IDENTITY;
                for i in 0..3 {
                    m[i][3] = fx(t[i]);
                }
                self.apply(m)
            }
            GeCmd::Color(c) => self.color = Some(bgr(*c)),
            GeCmd::MaterialColor0(w) => {
                if w & 0x8000 != 0 {
                    self.color = Some(bgr((*w & 0x7fff) as u16))
                }
            }
            GeCmd::Normal(n) => self.normal = Some(n.map(|x| x as f64 / 512.0)),
            GeCmd::TexCoord(t) => self.uv = Some([t[0] as f64 / 16.0, t[1] as f64 / 16.0]),
            GeCmd::Vertex16(v) => self.vertex(*v),
            GeCmd::Vertex10(v) => self.vertex(v.map(|x| x.wrapping_shl(6))),
            GeCmd::VertexXY(v) => self.vertex([v[0], v[1], l[2]]),
            GeCmd::VertexXZ(v) => self.vertex([v[0], l[1], v[1]]),
            GeCmd::VertexYZ(v) => self.vertex([l[0], v[0], v[1]]),
            GeCmd::VertexDiff(d) => self.vertex([
                l[0].wrapping_add(d[0]),
                l[1].wrapping_add(d[1]),
                l[2].wrapping_add(d[2]),
            ]),
            GeCmd::Begin(p) => {
                if self.prim.is_some() {
                    self.flush()
                }
                self.prim = Some(*p)
            }
            GeCmd::End => {
                self.flush();
                self.prim = None
            }
            _ => {}
        }
    }
}

/// Column-vector matrix from a row-vector `n`×`n` (`n` = 3 or 4) of fx32 values.
fn rowvec(v: &[i32], n: usize) -> Mat4 {
    let mut m = IDENTITY;
    for r in 0..n {
        for c in 0..n {
            m[c][r] = fx(v[r * n + c]);
        }
    }
    m
}

/// Run `cmds` and return triangles (three vertices each) plus warnings.
fn run(cmds: &[GeCmd]) -> (Vec<V>, Vec<String>) {
    let mut g = Gx {
        cur: IDENTITY,
        push: Vec::new(),
        store: [None; 32],
        mode: 2,
        color: None,
        normal: None,
        uv: None,
        last: [0; 3],
        prim: None,
        strip: Vec::new(),
        out: Vec::new(),
        warn: Vec::new(),
    };
    for c in cmds {
        g.cmd(c);
    }
    g.flush();
    g.warn.dedup();
    (g.out, g.warn)
}

#[derive(Default)]
struct Bin {
    data: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Bin {
    fn view(&mut self, b: &[u8], target: Option<u32>) -> usize {
        while !self.data.len().is_multiple_of(4) {
            self.data.push(0)
        }
        let mut v = json!({"buffer": 0, "byteOffset": self.data.len(), "byteLength": b.len()});
        if let Some(t) = target {
            v["target"] = json!(t);
        }
        self.data.extend_from_slice(b);
        self.views.push(v);
        self.views.len() - 1
    }
    fn floats(&mut self, v: &[f32], width: usize, ty: &str, minmax: bool) -> usize {
        let bytes: Vec<u8> = v.iter().flat_map(|f| f.to_le_bytes()).collect();
        let view = self.view(&bytes, Some(34962));
        let mut a = json!({"bufferView": view, "componentType": 5126, "count": v.len() / width, "type": ty});
        if minmax && !v.is_empty() {
            let mut lo = vec![f32::INFINITY; width];
            let mut hi = vec![f32::NEG_INFINITY; width];
            for c in v.chunks_exact(width) {
                for k in 0..width {
                    lo[k] = lo[k].min(c[k]);
                    hi[k] = hi[k].max(c[k]);
                }
            }
            a["min"] = json!(lo);
            a["max"] = json!(hi);
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }
}

/// Result of an export.
pub struct Export {
    pub glb: Vec<u8>,
    pub triangles: usize,
    pub warnings: Vec<String>,
}

fn wrap(repeat: bool, flip: bool) -> u32 {
    match (repeat, flip) {
        (false, _) => 33071,
        (true, false) => 10497,
        (true, true) => 33648,
    }
}

/// Export `parts` as one glTF scene with a mesh per part. Textures are embedded as
/// stored (uncompressed) PNGs.
pub fn export(parts: &[Part]) -> Export {
    let mut bin = Bin::default();
    let (mut meshes, mut nodes, mut mats, mut images, mut samplers, mut textures) =
        (vec![], vec![], vec![], vec![], vec![], vec![]);
    let mut warnings = Vec::new();
    let mut triangles = 0;
    for p in parts {
        let (tris, w) = run(&p.commands);
        warnings.extend(w.into_iter().map(|w| format!("{}: {w}", p.name)));
        if tris.is_empty() {
            continue;
        }
        triangles += tris.len() / 3;
        let size = p
            .texture
            .as_ref()
            .map(|t| (t.image.width as f64, t.image.height as f64));
        let mut posv = Vec::new();
        let mut nrm = Vec::new();
        let mut col = Vec::new();
        let mut tex = Vec::new();
        let has_n = tris.iter().all(|v| v.normal.is_some());
        let has_c = tris.iter().all(|v| v.color.is_some());
        let has_t = size.is_some() && tris.iter().all(|v| v.uv.is_some());
        for v in &tris {
            posv.extend(v.pos.map(|x| x as f32));
            if has_n {
                let n = v.normal.unwrap();
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-9);
                nrm.extend(n.map(|x| (x / l) as f32));
            }
            if has_c {
                col.extend(v.color.unwrap().map(|x| x as f32));
            }
            if has_t {
                let (w, h) = size.unwrap();
                let uv = v.uv.unwrap();
                tex.extend([(uv[0] / w) as f32, (uv[1] / h) as f32]);
            }
        }
        let mut attrs = json!({"POSITION": bin.floats(&posv, 3, "VEC3", true)});
        if has_n {
            attrs["NORMAL"] = json!(bin.floats(&nrm, 3, "VEC3", false));
        }
        if has_c {
            attrs["COLOR_0"] = json!(bin.floats(&col, 3, "VEC3", false));
        }
        if has_t {
            attrs["TEXCOORD_0"] = json!(bin.floats(&tex, 2, "VEC2", false));
        }
        let base = match (has_c, p.color) {
            (false, Some(c)) => bgr(c),
            _ => [1.0, 1.0, 1.0],
        };
        let mut pbr = json!({"baseColorFactor": [base[0], base[1], base[2], 1.0], "metallicFactor": 0.0, "roughnessFactor": 1.0});
        let mut mat = json!({"name": p.name, "doubleSided": true});
        if let (Some(t), true) = (&p.texture, has_t) {
            match formatkit_codec::encode_rgba_png_with(
                &t.image,
                usize::MAX,
                &formatkit_codec::PngEncodeOptions::STORED,
            ) {
                Ok(png) => {
                    let view = bin.view(&png, None);
                    images.push(json!({"bufferView": view, "mimeType": "image/png"}));
                    let r = t.param;
                    samplers.push(json!({"magFilter": 9728, "minFilter": 9728,
                        "wrapS": wrap(r & 1 << 16 != 0, r & 1 << 18 != 0),
                        "wrapT": wrap(r & 1 << 17 != 0, r & 1 << 19 != 0)}));
                    textures
                        .push(json!({"source": images.len() - 1, "sampler": samplers.len() - 1}));
                    pbr["baseColorTexture"] = json!({"index": textures.len() - 1});
                    if t.has_alpha {
                        mat["alphaMode"] = json!("MASK");
                    }
                }
                Err(e) => warnings.push(format!("{}: png: {e}", p.name)),
            }
        }
        mat["pbrMetallicRoughness"] = pbr;
        mats.push(mat);
        meshes.push(json!({"name": p.name, "primitives": [{"attributes": attrs, "material": mats.len() - 1, "mode": 4}]}));
        nodes.push(json!({"name": p.name, "mesh": meshes.len() - 1}));
    }
    let mut doc = json!({
        "asset": {"version": "2.0", "generator": "nds-onyx"},
        "scene": 0,
        "scenes": [{"nodes": (0..nodes.len()).collect::<Vec<_>>()}],
        "nodes": nodes,
    });
    if !meshes.is_empty() {
        doc["meshes"] = json!(meshes);
        doc["materials"] = json!(mats);
        doc["accessors"] = json!(bin.accessors);
        doc["bufferViews"] = json!(bin.views);
        doc["buffers"] = json!([{"byteLength": bin.data.len()}]);
    }
    if !images.is_empty() {
        doc["images"] = json!(images);
        doc["samplers"] = json!(samplers);
        doc["textures"] = json!(textures);
    }
    Export {
        glb: nds_g3d::gltf::glb(&doc, &bin.data),
        triangles,
        warnings,
    }
}
