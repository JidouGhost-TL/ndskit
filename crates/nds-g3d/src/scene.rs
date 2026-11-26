//! Bind-pose evaluation: run a model's SBC and its shapes' display lists the way the
//! geometry engine would, producing model-space triangles per drawn shape.
//!
//! Semantics, from G3D_BinaryFormat §3.2.1.7 (SBC table 3-18), §3.2.1.8 (envelope
//! matrices), the Intermediate File Format manual ("Vertex Position Coordinates
//! Transformation Matrix": single-weight vertices are stored in the node's local space,
//! weighted-envelope vertices in model space) and the NITRO Programming Manual §6.2
//! (matrix and vertex commands, primitive vertex order, figure 6-19):
//!
//! * `NODEDESC` multiplies the current matrix (restored from stack slot `src` when given)
//!   by the node's rest SRT and stores it to slot `dest` when given.
//! * `MTX` restores a stack slot; `POSSCALE` multiplies by `posScale` (or its inverse).
//! * `NODEMIX` stores `Σ ratio_i · stack[src_i] · invM(node_i)` to slot `dest`.
//! * `SHP` sends the shape's display list with the current matrix; `RestoreMatrix`
//!   inside the list reads the same stack.
//!
//! Matrices here are column-vector (`v' = M v`); NITRO matrices are row-vector
//! (`v' = v M`, translation in the last row) and are transposed on the way in.
#[allow(unused_imports)]
use crate::prelude::*;
use crate::gx::{GeCmd, Primitive};
use crate::model::Model;
use crate::sbc::SbcCmd;
use crate::{fx32, Result};

/// A 4×4 column-vector matrix, `m[row][col]`.
pub type Mat4 = [[f64; 4]; 4];

pub const IDENTITY: Mat4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

pub fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut m = [[0.0; 4]; 4];
    for (r, row) in m.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    m
}

pub fn transform_point(m: &Mat4, p: [f64; 3]) -> [f64; 3] {
    let mut o = [0.0; 3];
    for (r, v) in o.iter_mut().enumerate() {
        *v = m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3];
    }
    o
}

pub fn transform_dir(m: &Mat4, p: [f64; 3]) -> [f64; 3] {
    let mut o = [0.0; 3];
    for (r, v) in o.iter_mut().enumerate() {
        *v = m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2];
    }
    let l = (o[0] * o[0] + o[1] * o[1] + o[2] * o[2]).sqrt();
    if l > 1e-12 {
        o.map(|x| x / l)
    } else {
        o
    }
}

fn scale_mat(s: [f64; 3]) -> Mat4 {
    let mut m = IDENTITY;
    for i in 0..3 {
        m[i][i] = s[i];
    }
    m
}

/// Column-vector matrix from a row-vector 4×3 (`_00.._02, _10.., _20.., _30.._32`).
pub fn from_rowvec43(v: &[f64]) -> Mat4 {
    let mut m = IDENTITY;
    for r in 0..3 {
        for c in 0..3 {
            m[c][r] = v[r * 3 + c];
        }
        m[r][3] = v[9 + r];
    }
    m
}

/// Column-vector matrix from a row-vector 4×4.
fn from_rowvec44(v: &[f64]) -> Mat4 {
    let mut m = [[0.0; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            m[c][r] = v[r * 4 + c];
        }
    }
    m
}

/// Column-vector matrix from a row-vector 3×3.
fn from_rowvec33(v: &[f64]) -> Mat4 {
    let mut m = IDENTITY;
    for r in 0..3 {
        for c in 0..3 {
            m[c][r] = v[r * 3 + c];
        }
    }
    m
}

/// A node's rest transform as a column-vector matrix (`v_parent = T · R · S · v_local`).
pub fn node_local(model: &Model, node: usize) -> Mat4 {
    let Some(n) = model.nodes.nodes.get(node) else {
        return IDENTITY;
    };
    let r = n.rotation();
    let t = n.translation();
    let s = n.scale();
    let mut m = IDENTITY;
    for row in 0..3 {
        for col in 0..3 {
            // stored row-vector rotation: the column form is its transpose
            m[row][col] = r[col][row] * s[col];
        }
        m[row][3] = t[row];
    }
    m
}

/// A non-fatal oddity met while evaluating.
#[derive(Debug, Clone, PartialEq)]
pub enum Warning {
    /// A stack slot was read before anything was stored there.
    EmptyStackSlot(u8),
    /// Billboard nodes are evaluated without the billboard rotation.
    Billboard(u8),
    /// A NODEDESC result differs from parent-world × local.
    ParentMismatch(u8),
    /// Maya segment scale compensation or SI3D classic scale was approximated.
    ScaleRule(u8),
    /// An SBC command referenced a missing node/material/shape.
    BadReference(&'static str, u8),
    /// A display list `Begin` without `End`, or vertices outside `Begin`.
    PrimitiveState,
    /// `CALLDL` display lists are not evaluated.
    CallDl,
}

impl Warning {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::EmptyStackSlot(_) => "empty stack slot",
            Self::Billboard(_) => "billboard",
            Self::ParentMismatch(_) => "nodedesc parent mismatch",
            Self::ScaleRule(_) => "scale rule approximated",
            Self::BadReference(w, _) => w,
            Self::PrimitiveState => "primitive state",
            Self::CallDl => "calldl",
        }
    }
}

/// One evaluated vertex in model space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub pos: [f64; 3],
    pub normal: Option<[f64; 3]>,
    /// Vertex color (0..1), when a Color command was seen.
    pub color: Option<[f64; 3]>,
    /// Texture coordinates in texels.
    pub uv: Option<[f64; 2]>,
}

/// One `SHP` command's output: a triangle list.
#[derive(Debug, Clone, PartialEq)]
pub struct Draw {
    pub node: Option<u8>,
    pub material: Option<u8>,
    pub shape: u8,
    pub visible: bool,
    /// Vertices, three per triangle, counter-clockwise front faces.
    pub triangles: Vec<Vertex>,
}

/// Evaluated model.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    /// Model-space rest matrix of each node, from its NODEDESC.
    pub node_world: Vec<Option<Mat4>>,
    /// Parent node of each node, from NODEDESC (`None` for roots).
    pub node_parent: Vec<Option<u8>>,
    pub draws: Vec<Draw>,
    pub warnings: Vec<Warning>,
}

impl Scene {
    pub fn triangle_count(&self) -> usize {
        self.draws.iter().map(|d| d.triangles.len() / 3).sum()
    }
}

struct Gx<'a> {
    cur: Mat4,
    stack: &'a mut [Option<Mat4>; 32],
    push: Vec<Mat4>,
    mode: u32,
    color: Option<[f64; 3]>,
    normal: Option<[f64; 3]>,
    uv: Option<[f64; 2]>,
    last: [i16; 3],
    prim: Option<Primitive>,
    strip: Vec<Vertex>,
    out: Vec<Vertex>,
    warnings: &'a mut Vec<Warning>,
}

fn bgr555(c: u16) -> [f64; 3] {
    [
        (c & 0x1f) as f64 / 31.0,
        ((c >> 5) & 0x1f) as f64 / 31.0,
        ((c >> 10) & 0x1f) as f64 / 31.0,
    ]
}

impl Gx<'_> {
    fn flush(&mut self) {
        let v = core::mem::take(&mut self.strip);
        match self.prim {
            Some(Primitive::Triangles) => {
                for t in v.chunks_exact(3) {
                    self.out.extend_from_slice(t);
                }
            }
            Some(Primitive::Quads) => {
                for q in v.chunks_exact(4) {
                    self.out
                        .extend_from_slice(&[q[0], q[1], q[2], q[0], q[2], q[3]]);
                }
            }
            Some(Primitive::TriangleStrip) => {
                for i in 0..v.len().saturating_sub(2) {
                    if i % 2 == 0 {
                        self.out.extend_from_slice(&[v[i], v[i + 1], v[i + 2]]);
                    } else {
                        self.out.extend_from_slice(&[v[i + 1], v[i], v[i + 2]]);
                    }
                }
            }
            Some(Primitive::QuadStrip) => {
                let mut i = 0;
                while i + 3 < v.len() {
                    let (a, b, c, d) = (v[i], v[i + 1], v[i + 3], v[i + 2]);
                    self.out.extend_from_slice(&[a, b, c, a, c, d]);
                    i += 2;
                }
            }
            None => {}
        }
    }

    fn vertex(&mut self, raw: [i16; 3]) {
        self.last = raw;
        if self.prim.is_none() {
            self.warnings.push(Warning::PrimitiveState);
            return;
        }
        let p = raw.map(|x| x as f64 / 4096.0);
        self.strip.push(Vertex {
            pos: transform_point(&self.cur, p),
            normal: self.normal.map(|n| transform_dir(&self.cur, n)),
            color: self.color,
            uv: self.uv,
        });
    }

    fn positional(&self) -> bool {
        self.mode == 1 || self.mode == 2
    }

    fn apply(&mut self, m: Mat4) {
        if self.positional() {
            self.cur = mul(&self.cur, &m);
        }
    }

    fn run(&mut self, cmds: &[GeCmd]) {
        let f = |v: &[i32]| v.iter().map(|&x| fx32(x)).collect::<Vec<_>>();
        for c in cmds {
            match c {
                GeCmd::MatrixMode(m) => self.mode = *m,
                GeCmd::PushMatrix => self.push.push(self.cur),
                GeCmd::PopMatrix(n) => {
                    for _ in 0..(*n).max(0) {
                        if let Some(m) = self.push.pop() {
                            self.cur = m;
                        }
                    }
                }
                GeCmd::StoreMatrix(i) => self.stack[*i as usize & 31] = Some(self.cur),
                GeCmd::RestoreMatrix(i) => match self.stack[*i as usize & 31] {
                    Some(m) => self.cur = m,
                    None => self.warnings.push(Warning::EmptyStackSlot(*i as u8)),
                },
                GeCmd::Identity => {
                    if self.positional() {
                        self.cur = IDENTITY
                    }
                }
                GeCmd::LoadMatrix44(m) => {
                    if self.positional() {
                        self.cur = from_rowvec44(&f(m))
                    }
                }
                GeCmd::LoadMatrix43(m) => {
                    if self.positional() {
                        self.cur = from_rowvec43(&f(m))
                    }
                }
                GeCmd::MultMatrix44(m) => self.apply(from_rowvec44(&f(m))),
                GeCmd::MultMatrix43(m) => self.apply(from_rowvec43(&f(m))),
                GeCmd::MultMatrix33(m) => self.apply(from_rowvec33(&f(m))),
                GeCmd::Scale(s) => self.apply(scale_mat([fx32(s[0]), fx32(s[1]), fx32(s[2])])),
                GeCmd::Translate(t) => {
                    let mut m = IDENTITY;
                    for i in 0..3 {
                        m[i][3] = fx32(t[i]);
                    }
                    self.apply(m)
                }
                GeCmd::Color(c) => self.color = Some(bgr555(*c)),
                GeCmd::MaterialColor0(w) => {
                    if w & 0x8000 != 0 {
                        self.color = Some(bgr555((*w & 0x7fff) as u16));
                    }
                }
                GeCmd::Normal(n) => self.normal = Some(n.map(|x| x as f64 / 512.0)),
                GeCmd::TexCoord(t) => self.uv = Some([t[0] as f64 / 16.0, t[1] as f64 / 16.0]),
                GeCmd::Vertex16(v) => self.vertex(*v),
                GeCmd::Vertex10(v) => self.vertex(v.map(|x| x.wrapping_shl(6))),
                GeCmd::VertexXY(v) => self.vertex([v[0], v[1], self.last[2]]),
                GeCmd::VertexXZ(v) => self.vertex([v[0], self.last[1], v[1]]),
                GeCmd::VertexYZ(v) => self.vertex([self.last[0], v[0], v[1]]),
                GeCmd::VertexDiff(d) => {
                    let l = self.last;
                    self.vertex([
                        l[0].wrapping_add(d[0]),
                        l[1].wrapping_add(d[1]),
                        l[2].wrapping_add(d[2]),
                    ])
                }
                GeCmd::Begin(p) => {
                    if self.prim.is_some() {
                        self.flush();
                    }
                    self.prim = Some(*p);
                }
                GeCmd::End => {
                    self.flush();
                    self.prim = None;
                }
                _ => {}
            }
        }
    }
}

/// Model-space rest matrices computed from NODEDESC parent links alone.
pub fn world_by_parent(model: &Model) -> Vec<Option<Mat4>> {
    let n = model.nodes.nodes.len();
    let mut world: Vec<Option<Mat4>> = vec![None; n];
    for c in &model.sbc.commands {
        if let SbcCmd::NodeDesc {
            node_id, parent_id, ..
        } = *c
        {
            let (ni, pi) = (node_id as usize, parent_id as usize);
            if ni >= n {
                continue;
            }
            let parent = if pi == ni {
                IDENTITY
            } else {
                world.get(pi).copied().flatten().unwrap_or(IDENTITY)
            };
            world[ni] = Some(mul(&parent, &node_local(model, ni)));
        }
    }
    world
}

fn close(a: &Mat4, b: &Mat4) -> bool {
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .all(|(x, y)| (x - y).abs() <= 1e-3 * (1.0 + x.abs().max(y.abs())))
}

fn restore(stack: &[Option<Mat4>; 32], i: u8, cur: &mut Mat4, w: &mut Vec<Warning>) {
    match stack[i as usize & 31] {
        Some(m) => *cur = m,
        None => w.push(Warning::EmptyStackSlot(i)),
    }
}

/// Evaluate a model in its bind pose.
pub fn evaluate(model: &Model) -> Result<Scene> {
    let nn = model.nodes.nodes.len();
    let mut stack: [Option<Mat4>; 32] = [None; 32];
    let mut cur = IDENTITY;
    let mut warnings = Vec::new();
    let mut node_world = vec![None; nn];
    let mut node_parent = vec![None; nn];
    let by_parent = world_by_parent(model);
    let mut draws = Vec::new();
    let (mut node, mut mat, mut visible) = (None, None, true);
    let pos_scale = fx32(model.info.pos_scale);
    let inv_pos_scale = fx32(model.info.inv_pos_scale);
    let evp: Vec<Mat4> = model
        .evp
        .iter()
        .map(|e| from_rowvec43(&e.inv_m.iter().map(|&x| fx32(x)).collect::<Vec<_>>()))
        .collect();
    for c in &model.sbc.commands {
        match c {
            SbcCmd::NodeDesc {
                node_id,
                parent_id,
                flags,
                dest,
                src,
                ..
            } => {
                if let Some(s) = src {
                    restore(&stack, *s, &mut cur, &mut warnings);
                }
                let ni = *node_id as usize;
                if ni >= nn {
                    warnings.push(Warning::BadReference("bad node reference", *node_id));
                    continue;
                }
                let mut local = node_local(model, ni);
                let ssc = *flags & crate::sbc::NODEDESC_FLAG_MAYASSC_APPLY != 0;
                if ssc {
                    // segment scale compensate: the parent's own scale is not inherited
                    let ps = model
                        .nodes
                        .nodes
                        .get(*parent_id as usize)
                        .map(|p| p.scale())
                        .unwrap_or([1.0; 3]);
                    local = mul(
                        &scale_mat(ps.map(|s| if s != 0.0 { 1.0 / s } else { 1.0 })),
                        &local,
                    );
                    warnings.push(Warning::ScaleRule(*node_id));
                }
                if model.info.scaling_rule == 2 {
                    warnings.push(Warning::ScaleRule(*node_id));
                }
                cur = mul(&cur, &local);
                if let Some(d) = dest {
                    stack[*d as usize & 31] = Some(cur);
                }
                node_world[ni] = Some(cur);
                node_parent[ni] = (*parent_id != *node_id).then_some(*parent_id);
                if !ssc && model.info.scaling_rule != 2 {
                    if let Some(w) = by_parent[ni] {
                        if !close(&w, &cur) {
                            warnings.push(Warning::ParentMismatch(*node_id));
                        }
                    }
                }
            }
            SbcCmd::Billboard {
                node_id, dest, src, ..
            } => {
                if let Some(s) = src {
                    restore(&stack, *s, &mut cur, &mut warnings);
                }
                warnings.push(Warning::Billboard(*node_id));
                if let Some(d) = dest {
                    stack[*d as usize & 31] = Some(cur);
                }
            }
            SbcCmd::Mtx { idx, .. } => restore(&stack, *idx, &mut cur, &mut warnings),
            SbcCmd::PosScale { opt } => {
                let s = if opt & 1 != 0 {
                    inv_pos_scale
                } else {
                    pos_scale
                };
                cur = mul(&cur, &scale_mat([s; 3]));
            }
            SbcCmd::NodeMix { dest, terms, .. } => {
                let total: f64 = terms.iter().map(|t| t.ratio as f64).sum();
                let mut m = [[0.0; 4]; 4];
                for t in terms {
                    let Some(w) = stack[t.src_idx as usize & 31] else {
                        warnings.push(Warning::EmptyStackSlot(t.src_idx));
                        continue;
                    };
                    let inv = evp.get(t.node_id as usize).copied().unwrap_or(IDENTITY);
                    let k = if total > 0.0 {
                        t.ratio as f64 / total
                    } else {
                        0.0
                    };
                    let p = mul(&w, &inv);
                    for r in 0..4 {
                        for c in 0..4 {
                            m[r][c] += k * p[r][c];
                        }
                    }
                }
                stack[*dest as usize & 31] = Some(m);
            }
            SbcCmd::Node {
                node_id,
                visibility,
                ..
            } => {
                node = Some(*node_id);
                visible = visibility & 1 != 0;
            }
            SbcCmd::Mat { mat_id, .. } => {
                if (*mat_id as usize) >= model.materials.materials.len() {
                    warnings.push(Warning::BadReference("bad material reference", *mat_id));
                }
                mat = Some(*mat_id);
            }
            SbcCmd::Shp { shp_id, .. } => {
                let Some(shape) = model.shapes.shapes.get(*shp_id as usize) else {
                    warnings.push(Warning::BadReference("bad shape reference", *shp_id));
                    continue;
                };
                let mut gx = Gx {
                    cur,
                    stack: &mut stack,
                    push: Vec::new(),
                    mode: 2,
                    color: None,
                    normal: None,
                    uv: None,
                    last: [0; 3],
                    prim: None,
                    strip: Vec::new(),
                    out: Vec::new(),
                    warnings: &mut warnings,
                };
                gx.run(&shape.dl.commands());
                if gx.prim.is_some() {
                    gx.flush();
                }
                let tris = core::mem::take(&mut gx.out);
                cur = gx.cur;
                draws.push(Draw {
                    node,
                    material: mat,
                    shape: *shp_id,
                    visible,
                    triangles: tris,
                });
            }
            SbcCmd::CallDl { .. } => warnings.push(Warning::CallDl),
            SbcCmd::Nop { .. }
            | SbcCmd::Ret { .. }
            | SbcCmd::EnvMap { .. }
            | SbcCmd::PrjMap { .. } => {}
        }
    }
    Ok(Scene {
        node_world,
        node_parent,
        draws,
        warnings,
    })
}
