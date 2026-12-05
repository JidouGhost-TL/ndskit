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
use formatkit_gltf::{
    AlphaMode, GltfBuilder, MagFilter, Material, Mesh, MeshPrimitive, MinFilter, Node,
    PrimitiveMode, Sampler, VertexColors, WrapMode,
};
use nds_g3d::gx::{GeCmd, Primitive};
use nds_g3d::scene::{from_rowvec43, mul, transform_dir, transform_point, Mat4, IDENTITY};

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
                for tri in formatkit_gltf::triangle_strip(v) {
                    out.extend_from_slice(&tri);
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

/// Result of an export.
pub struct Export {
    pub glb: Vec<u8>,
    pub triangles: usize,
    pub warnings: Vec<String>,
}

fn wrap(repeat: bool, flip: bool) -> WrapMode {
    match (repeat, flip) {
        (false, _) => WrapMode::ClampToEdge,
        (true, false) => WrapMode::Repeat,
        (true, true) => WrapMode::MirroredRepeat,
    }
}

/// Export `parts` as one glTF scene with a mesh per part. Textures are embedded as
/// stored (uncompressed) PNGs.
pub fn export(parts: &[Part]) -> Export {
    let mut builder = GltfBuilder::new();
    builder.set_generator("nds-onyx");
    let mut scene_nodes = Vec::new();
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
        let mut positions = Vec::with_capacity(tris.len());
        let mut normals = Vec::new();
        let mut colors_rgb = Vec::new();
        let mut uvs = Vec::new();
        let has_n = tris.iter().all(|v| v.normal.is_some());
        let has_c = tris.iter().all(|v| v.color.is_some());
        let has_t = size.is_some() && tris.iter().all(|v| v.uv.is_some());
        for v in &tris {
            positions.push(v.pos.map(|x| x as f32));
            if has_n {
                let n = v.normal.unwrap();
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-9);
                normals.push(n.map(|x| (x / l) as f32));
            }
            if has_c {
                colors_rgb.push(v.color.unwrap().map(|x| x as f32));
            }
            if has_t {
                let (w, h) = size.unwrap();
                let uv = v.uv.unwrap();
                uvs.push([(uv[0] / w) as f32, (uv[1] / h) as f32]);
            }
        }
        let base = match (has_c, p.color) {
            (false, Some(c)) => bgr(c),
            _ => [1.0, 1.0, 1.0],
        };
        let mut alpha_mode = AlphaMode::Opaque;
        let mut tex_idx = None;
        if let (Some(t), true) = (&p.texture, has_t) {
            match builder.add_png_image(&t.image, formatkit_image::PngEncodeOptions::STORED, 64 << 20)
            {
                Ok(img_idx) => {
                    let r = t.param;
                    let sampler = builder.add_sampler(Sampler {
                        mag_filter: Some(MagFilter::Nearest),
                        min_filter: Some(MinFilter::Nearest),
                        wrap_s: wrap(r & 1 << 16 != 0, r & 1 << 18 != 0),
                        wrap_t: wrap(r & 1 << 17 != 0, r & 1 << 19 != 0),
                    });
                    tex_idx = Some(
                        builder
                            .add_texture(img_idx, Some(sampler))
                            .expect("valid image and sampler handles"),
                    );
                    if t.has_alpha {
                        alpha_mode = AlphaMode::Mask { cutoff: 0.5 };
                    }
                }
                Err(e) => warnings.push(format!("{}: png: {e}", p.name)),
            }
        }
        let mat_idx = builder
            .add_material(Material {
                name: Some(p.name.clone()),
                base_color_factor: [base[0] as f32, base[1] as f32, base[2] as f32, 1.0],
                base_color_texture: tex_idx,
                metallic_factor: 0.0,
                roughness_factor: 1.0,
                alpha_mode,
                double_sided: true,
                unlit: false,
            })
            .expect("finite PBR material parameters");
        let indices: Vec<u32> = (0..positions.len() as u32).collect();
        let prim = MeshPrimitive {
            material: Some(mat_idx),
            mode: PrimitiveMode::Triangles,
            positions,
            normals: has_n.then_some(normals),
            texcoords_0: has_t.then_some(uvs),
            colors_0: has_c.then_some(VertexColors::Rgb(colors_rgb)),
            indices: Some(indices),
            ..MeshPrimitive::default()
        };
        let mesh_idx = builder
            .add_mesh(Mesh {
                name: Some(p.name.clone()),
                primitives: vec![prim],
            })
            .expect("valid mesh primitive");
        let node_idx = builder
            .add_node(Node {
                name: Some(p.name.clone()),
                mesh: Some(mesh_idx),
                ..Node::default()
            })
            .expect("valid mesh node");
        scene_nodes.push(node_idx);
    }
    Export {
        glb: builder
            .try_finish_glb(&scene_nodes)
            .expect("GLB size fits in u32"),
        triangles,
        warnings,
    }
}
