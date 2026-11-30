//! `.nsbca` joint (character) animation (`BCA0` / block `JNT0`).
//!
//! Source: `G3D_BinaryFormat.pdf` §3.3 (JointAnmSet / JointAnm pseudo-structs, tables
//! 3-26..3-34; compressed rotations per §3.2.1.4 table 3-11) and `res_struct.h`
//! `NNSG3dResJntAnm`, `NNSG3dJntAnmSRTTag`, `NNSG3dJntAnmTInfo/RInfo/SInfo`,
//! `NNSG3dJntAnmPivotInfo`, `NNSG3dJntAnmRIdx`:
//!
//! ```text
//! NNSG3dResAnmHeader anmHeader;   // 'J', 'CA'
//! u16 numFrame; u16 numNode; u32 flag; u32 ofsRot3; u32 ofsRot5;
//! u16 ofsTag[numNode]; PADDING(4);
//! TagData { u32 flag; tx ty tz; r; sx sy sz }   // present per the SRTINFO bits
//! ```
//! Each track is either a constant (translation `fx32`; rotation `u32` RotIdx; scale
//! `fx32 scale, invScale`) or `{u32 info; u32 offset}` locating a frame-format array
//! (offset from the JointAnm start): fx16/fx32 translations, u16 RotIdx values, or
//! fx16/fx32 `(scale, invScale)` pairs. A RotIdx with bit 15 set indexes the 6-byte
//! pivot-compressed `rot3` table, otherwise the 10-byte `rot5` table.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};
use serde_json::{json, Value};

use crate::anmset::{Anim, AnimFile, AnmHeader, Codec};
use crate::frame::{data_count, fx, index_pair, sample_i32, FrameStep};
use crate::layout::{array_len, end_of, Bytes, Canvas, Claims};

/// `NNS_G3D_JNTANM_OPTION_INTERPOLATION`.
pub const OPTION_INTERPOLATION: u32 = 0x01;
/// `NNS_G3D_JNTANM_OPTION_END_TO_START_INTERPOLATION`.
pub const OPTION_END_TO_START_INTERPOLATION: u32 = 0x02;

/// `NNSG3dJntAnmSRTTag` bits.
pub mod srt {
    pub const IDENTITY: u32 = 0x0000_0001;
    pub const IDENTITY_T: u32 = 0x0000_0002;
    pub const BASE_T: u32 = 0x0000_0004;
    pub const CONST_TX: u32 = 0x0000_0008;
    pub const CONST_TY: u32 = 0x0000_0010;
    pub const CONST_TZ: u32 = 0x0000_0020;
    pub const IDENTITY_R: u32 = 0x0000_0040;
    pub const BASE_R: u32 = 0x0000_0080;
    pub const CONST_R: u32 = 0x0000_0100;
    pub const IDENTITY_S: u32 = 0x0000_0200;
    pub const BASE_S: u32 = 0x0000_0400;
    pub const CONST_SX: u32 = 0x0000_0800;
    pub const CONST_SY: u32 = 0x0000_1000;
    pub const CONST_SZ: u32 = 0x0000_2000;
    pub const NODE_MASK: u32 = 0xFF00_0000;
    pub const NODE_SHIFT: u32 = 24;
    /// Bits with no documented meaning.
    pub const RESERVED: u32 = 0x00FF_C000;
}

/// `NNS_G3D_JNTANM_RIDX_PIVOT`.
pub const RIDX_PIVOT: u16 = 0x8000;
/// A RotIdx with this bit set indexes 4-byte packed rotations (corpus-derived; read by an
/// application's own joint evaluator that replaces the runtime one): the low 14 bits are
/// the index, bit 15 still selects the pivot table. The packed tables sit at `ofsRot3` /
/// `ofsRot5` in place of the 6- and 10-byte tables. See [`packed_pivot_matrix`] and
/// [`packed_euler_matrix`].
pub const RIDX_PACKED: u16 = 0x4000;

/// `(sin, cos)` in fx16 units for angle index `i` (0..4096, a full turn): the runtime's
/// sine table, `floor(sin(2πi/4096) · 4096 + 0.5)` per entry.
pub fn sin_cos_index(i: usize) -> (i32, i32) {
    let a = 2.0 * core::f64::consts::PI * (i & 0xFFF) as f64 / 4096.0;
    let q = |x: f64| libm::floor(x * 4096.0 + 0.5) as i32;
    (q(libm::sin(a)), q(libm::cos(a)))
}

/// A packed pivot rotation word: bits 0–10 and 11–21 are angles (`index · 2` into the
/// sine table) giving the two in-plane values A and B, bits 22–25 the pivot element,
/// bit 27 its sign (±1), and bits 28–31 negate the four in-plane elements (A, B, B, A in
/// the order rows-then-columns, as for the 6-byte pivot rotation).
pub fn packed_pivot_matrix(w: u32) -> [i32; 9] {
    let mut m = [0i32; 9];
    let p = ((w >> 22) & 0xF) as usize;
    if p > 8 {
        return m;
    }
    m[p] = if w & 0x0800_0000 != 0 { -4096 } else { 4096 };
    let a = sin_cos_index(((w & 0x7FF) as usize) << 1).0;
    let b = sin_cos_index((((w >> 11) & 0x7FF) as usize) << 1).0;
    let (r, c) = (p / 3, p % 3);
    let rows: Vec<usize> = (0..3).filter(|&i| i != r).collect();
    let cols: Vec<usize> = (0..3).filter(|&i| i != c).collect();
    let neg = |v: i32, bit: u32| if w & bit != 0 { -v } else { v };
    m[rows[0] * 3 + cols[0]] = neg(a, 1 << 28);
    m[rows[0] * 3 + cols[1]] = neg(b, 1 << 29);
    m[rows[1] * 3 + cols[0]] = neg(b, 1 << 30);
    m[rows[1] * 3 + cols[1]] = neg(a, 1 << 31);
    m
}

/// A packed Euler rotation word: three 10-bit angles x (bits 0–9), y (10–19) and z
/// (20–29), each `index · 4` into the sine table; the matrix is `Rz · Ry · Rx` in the
/// runtime's row-vector layout, with fx products shifted right by 12 in the order the
/// evaluator computes them.
pub fn packed_euler_matrix(w: u32) -> [i32; 9] {
    let (sx, cx) = sin_cos_index(((w & 0x3FF) as usize) << 2);
    let (sy, cy) = sin_cos_index((((w >> 10) & 0x3FF) as usize) << 2);
    let (sz, cz) = sin_cos_index((((w >> 20) & 0x3FF) as usize) << 2);
    let t = (sy * sx) >> 12;
    let u = (sy * cx) >> 12;
    [
        (cy * cz) >> 12,
        (cy * sz) >> 12,
        -sy,
        (t * cz - cx * sz) >> 12,
        (t * sz + cx * cz) >> 12,
        (sx * cy) >> 12,
        (u * cz + sx * sz) >> 12,
        (u * sz - sx * cz) >> 12,
        (cy * cx) >> 12,
    ]
}

/// A frame-format track's info word (`NNSG3dJntAnm[TRS]Info`): bits 31–30 step,
/// bit 29 FX16ARRAY (translation/scale only), bits 28–16 LAST_INTERP.
///
/// Rotation infos have no FX16ARRAY bit; on the corpus a step-1 rotation of 8192 frames
/// or more carries `LAST_INTERP = numFrame` into bit 29, so for rotations bits 29–16 are
/// read as one 14-bit field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackInfo {
    pub step: FrameStep,
    pub fx16: bool,
    pub last_interp: u16,
}

impl TrackInfo {
    fn parse(w: u32, rotation: bool) -> Result<Self> {
        if w & 0xFFFF != 0 {
            return Err(Error::InvalidField {
                what: "joint track info",
                value: w as u64,
            });
        }
        let (fx16, mask) = if rotation {
            (false, 0x3FFF)
        } else {
            (w & 0x2000_0000 != 0, 0x1FFF)
        };
        Ok(Self {
            step: FrameStep::from_bits(w >> 30)?,
            fx16,
            last_interp: (w >> 16 & mask) as u16,
        })
    }

    fn word(&self) -> u32 {
        self.step.bits() << 30 | (self.fx16 as u32) << 29 | (self.last_interp as u32) << 16
    }

    fn count(&self, num_frame: u16) -> Result<usize> {
        data_count(self.step, self.last_interp as u32, num_frame)
    }
}

/// Fixed-point values of a scalar track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FxArray {
    Fx16(Vec<i16>),
    Fx32(Vec<i32>),
}

impl FxArray {
    fn values(&self) -> Vec<i32> {
        match self {
            Self::Fx16(v) => v.iter().map(|&x| x as i32).collect(),
            Self::Fx32(v) => v.clone(),
        }
    }
}

/// One translation component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransTrack {
    /// `fx32 const_trans`.
    Const(i32),
    Anim {
        info: TrackInfo,
        offset: u32,
        data: FxArray,
    },
}

/// The rotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RotTrack {
    /// `u32 const_offset`: a RotIdx.
    Const(u32),
    Anim {
        info: TrackInfo,
        offset: u32,
        /// RotIdx values, the documented count. Corpus files pad step-2/4 rotation
        /// arrays up to `(LAST_INTERP >> shift) + step` entries with values that are not
        /// always valid indices; the padding is left to the block residue.
        idx: Vec<u16>,
    },
}

/// One scale component: `(scale, invScale)` values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScaleTrack {
    Const {
        scale: i32,
        inv: i32,
    },
    Anim {
        info: TrackInfo,
        offset: u32,
        /// `(scale, invScale)` pairs; fx16 values widened when `info.fx16`.
        data: Vec<[i32; 2]>,
    },
}

/// One node's TagData.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeTag {
    /// `NNSG3dJntAnmSRTTag` word (node ID in bits 31–24).
    pub flag: u32,
    /// Present unless IDENTITY, IDENTITY_T or BASE_T.
    pub trans: Option<[TransTrack; 3]>,
    /// Present unless IDENTITY, IDENTITY_R or BASE_R.
    pub rot: Option<RotTrack>,
    /// Present unless IDENTITY, IDENTITY_S or BASE_S.
    pub scale: Option<[ScaleTrack; 3]>,
}

/// How a node's T, R or S is produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Zero translation / identity rotation / unit scale.
    Identity,
    /// The model's own value.
    Base,
    /// Data in the animation.
    Data,
}

impl Source {
    fn label(self) -> &'static str {
        match self {
            Self::Identity => "identity",
            Self::Base => "base",
            Self::Data => "data",
        }
    }
}

impl NodeTag {
    /// The node ID (`NODE_MASK`).
    pub fn node_id(&self) -> u8 {
        (self.flag >> srt::NODE_SHIFT) as u8
    }

    fn source(&self, identity: u32, base: u32) -> Source {
        if self.flag & (srt::IDENTITY | identity) != 0 {
            Source::Identity
        } else if self.flag & base != 0 {
            Source::Base
        } else {
            Source::Data
        }
    }

    pub fn trans_source(&self) -> Source {
        self.source(srt::IDENTITY_T, srt::BASE_T)
    }

    pub fn rot_source(&self) -> Source {
        self.source(srt::IDENTITY_R, srt::BASE_R)
    }

    pub fn scale_source(&self) -> Source {
        self.source(srt::IDENTITY_S, srt::BASE_S)
    }

    fn rot_indices(&self) -> Vec<u16> {
        match &self.rot {
            Some(RotTrack::Const(i)) => vec![*i as u16],
            Some(RotTrack::Anim { idx, .. }) => idx.clone(),
            None => Vec::new(),
        }
    }
}

/// A pivot-compressed rotation (`JointAnmRot3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rot3 {
    /// `NNSG3dJntAnmPivotInfo`: IdxPivot 3..0, MINUS 4, SIGN_REVC 5, SIGN_REVD 6.
    pub info: u16,
    pub a: i16,
    pub b: i16,
}

impl Rot3 {
    /// The matrix (fx, row-major `_00.._22`).
    pub fn matrix(&self) -> [i32; 9] {
        let p = (self.info & 0xF) as usize;
        let mut m = [0i32; 9];
        m[p] = if self.info & 0x10 != 0 { -4096 } else { 4096 };
        let (r, c) = (p / 3, p % 3);
        let rows: Vec<usize> = (0..3).filter(|&i| i != r).collect();
        let cols: Vec<usize> = (0..3).filter(|&i| i != c).collect();
        let (a, b) = (self.a as i32, self.b as i32);
        m[rows[0] * 3 + cols[0]] = a;
        m[rows[0] * 3 + cols[1]] = b;
        m[rows[1] * 3 + cols[0]] = if self.info & 0x20 != 0 { -b } else { b };
        m[rows[1] * 3 + cols[1]] = if self.info & 0x40 != 0 { -a } else { a };
        m
    }
}

/// A 10-byte rotation (`JointAnmRot5`): `_00 _01 _02 _10 _11` in the upper 13 bits of
/// each word; their low 3 bits carry `_12` (bits 11–9, 8–6, 5–3, 2–0, and the sign).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rot5(pub [u16; 5]);

impl Rot5 {
    /// `_12` as fx16: twelve magnitude-order bits plus the sign from the fifth word,
    /// read as a 13-bit two's-complement value.
    pub fn m12(&self) -> i32 {
        let w = self.0;
        let low = ((w[0] & 7) as i32) << 9
            | ((w[1] & 7) as i32) << 6
            | ((w[2] & 7) as i32) << 3
            | (w[3] & 7) as i32;
        let v = (w[4] as i32 & 1) << 12 | low;
        (v << 19) >> 19
    }

    /// The matrix (fx, row-major); the third row is the cross product of the first two.
    pub fn matrix(&self) -> [i32; 9] {
        let e: Vec<i32> = self.0.iter().map(|&x| (x as i16 as i32) >> 3).collect();
        let r0 = [e[0], e[1], e[2]];
        let r1 = [e[3], e[4], self.m12()];
        let cross = |a: i32, b: i32, c: i32, d: i32| {
            ((a as i64 * b as i64 - c as i64 * d as i64) >> 12) as i32
        };
        let r2 = [
            cross(r0[1], r1[2], r0[2], r1[1]),
            cross(r0[2], r1[0], r0[0], r1[2]),
            cross(r0[0], r1[1], r0[1], r1[0]),
        ];
        [
            r0[0], r0[1], r0[2], r1[0], r1[1], r1[2], r2[0], r2[1], r2[2],
        ]
    }
}

/// One joint animation (`NNSG3dResJntAnm`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JntAnm {
    pub header: AnmHeader,
    pub num_frame: u16,
    /// `NNSG3dJntAnmOption`.
    pub flag: u32,
    pub ofs_rot3: u32,
    pub ofs_rot5: u32,
    /// `ofsTag[numNode]`, offsets from the JointAnm start.
    pub ofs_tag: Vec<u16>,
    /// The tag at each `ofsTag` (one per node; shared offsets repeat).
    pub tags: Vec<NodeTag>,
    /// `rot3` entries `0..=max referenced`.
    pub rot3: Vec<Rot3>,
    /// `rot5` entries `0..=max referenced`.
    pub rot5: Vec<Rot5>,
    /// Packed pivot rotations ([`RIDX_PACKED`] with [`RIDX_PIVOT`]) at `ofsRot3`.
    pub packed3: Vec<u32>,
    /// Packed Euler rotations ([`RIDX_PACKED`]) at `ofsRot5`.
    pub packed5: Vec<u32>,
}

/// A `.nsbca` file.
pub type Nsbca = AnimFile<JntAnm>;

/// A sampled node pose at one frame: fx values; `None` where the model supplies it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pose {
    pub trans: Option<[i32; 3]>,
    /// Row-major 3x3 (row-vector convention, `v' = v * M`).
    pub rot: Option<[i32; 9]>,
    pub scale: Option<[i32; 3]>,
}

impl JntAnm {
    /// Matrix for a RotIdx.
    pub fn rot_matrix(&self, ridx: u16) -> Option<[i32; 9]> {
        if ridx & RIDX_PACKED != 0 {
            let i = (ridx & 0x3FFF) as usize;
            return if ridx & RIDX_PIVOT != 0 {
                self.packed3.get(i).map(|&w| packed_pivot_matrix(w))
            } else {
                self.packed5.get(i).map(|&w| packed_euler_matrix(w))
            };
        }
        let i = (ridx & !RIDX_PIVOT) as usize;
        if ridx & RIDX_PIVOT != 0 {
            self.rot3.get(i).map(Rot3::matrix)
        } else {
            self.rot5.get(i).map(Rot5::matrix)
        }
    }

    fn sample_rot(&self, tag: &NodeTag, frame: u32) -> Option<[i32; 9]> {
        match tag.rot.as_ref()? {
            RotTrack::Const(i) => self.rot_matrix(*i as u16),
            RotTrack::Anim { info, idx, .. } => {
                let (i0, i1, w1) = index_pair(info.step, info.last_interp as u32, frame, idx.len());
                let m0 = self.rot_matrix(*idx.get(i0)?)?;
                if w1 == 0 {
                    return Some(m0);
                }
                let m1 = self.rot_matrix(idx[i1])?;
                let w0 = info.step.step() - w1;
                let mut m = [0; 9];
                for k in 0..9 {
                    m[k] = ((m0[k] as i64 * w0 as i64 + m1[k] as i64 * w1 as i64)
                        >> info.step.shift()) as i32;
                }
                Some(m)
            }
        }
    }

    /// Sample node tag `node` at integer `frame` with the documented frame-format rule
    /// (culled frames linearly interpolated, rotation matrices element-wise).
    pub fn sample(&self, node: usize, frame: u32) -> Pose {
        let tag = &self.tags[node];
        let trans = match tag.trans_source() {
            Source::Identity => Some([0; 3]),
            Source::Base => None,
            Source::Data => tag.trans.as_ref().map(|t| {
                let mut v = [0; 3];
                for (o, tr) in v.iter_mut().zip(t) {
                    *o = match tr {
                        TransTrack::Const(c) => *c,
                        TransTrack::Anim { info, data, .. } => {
                            sample_i32(&data.values(), info.step, info.last_interp as u32, frame)
                        }
                    };
                }
                v
            }),
        };
        let rot = match tag.rot_source() {
            Source::Identity => Some([4096, 0, 0, 0, 4096, 0, 0, 0, 4096]),
            Source::Base => None,
            Source::Data => self.sample_rot(tag, frame),
        };
        let scale = match tag.scale_source() {
            Source::Identity => Some([4096; 3]),
            Source::Base => None,
            Source::Data => tag.scale.as_ref().map(|s| {
                let mut v = [0; 3];
                for (o, sc) in v.iter_mut().zip(s) {
                    *o = match sc {
                        ScaleTrack::Const { scale, .. } => *scale,
                        ScaleTrack::Anim { info, data, .. } => {
                            let vals: Vec<i32> = data.iter().map(|p| p[0]).collect();
                            sample_i32(&vals, info.step, info.last_interp as u32, frame)
                        }
                    };
                }
                v
            }),
        };
        Pose { trans, rot, scale }
    }

    /// JSON with every node sampled on every frame (reals; rotation as a row-major
    /// matrix in the G3D row-vector convention).
    pub fn to_json(&self) -> Value {
        let nodes: Vec<Value> = self
            .tags
            .iter()
            .enumerate()
            .map(|(n, tag)| {
                let poses: Vec<Pose> = (0..self.num_frame as u32)
                    .map(|f| self.sample(n, f))
                    .collect();
                let vec3 = |v: Option<[i32; 3]>| v.map_or(Value::Null, |v| json!(v.map(fx)));
                let tr: Vec<Value> = poses.iter().map(|p| vec3(p.trans)).collect();
                let sc: Vec<Value> = poses.iter().map(|p| vec3(p.scale)).collect();
                let ro: Vec<Value> = poses
                    .iter()
                    .map(|p| p.rot.map_or(Value::Null, |m| json!(m.map(fx))))
                    .collect();
                let track = |src: Source, frames: Vec<Value>| {
                    if src == Source::Data {
                        json!({"source": src.label(), "frames": frames})
                    } else {
                        json!({"source": src.label()})
                    }
                };
                json!({
                    "index": n,
                    "node": tag.node_id(),
                    "flag": tag.flag,
                    "trans": track(tag.trans_source(), tr),
                    "rot": track(tag.rot_source(), ro),
                    "scale": track(tag.scale_source(), sc),
                })
            })
            .collect();
        let mut doc = json!({
            "num_frame": self.num_frame,
            "num_node": self.tags.len(),
            "revision": self.header.revision,
            "interpolation": self.flag & OPTION_INTERPOLATION != 0,
            "interp_end_to_start": self.flag & OPTION_END_TO_START_INTERPOLATION != 0,
            "rot3_count": self.rot3.len(),
            "rot5_count": self.rot5.len(),
            "nodes": nodes,
        });
        if !self.packed3.is_empty() || !self.packed5.is_empty() {
            doc["packed_rot3_count"] = json!(self.packed3.len());
            doc["packed_rot5_count"] = json!(self.packed5.len());
        }
        doc
    }
}

fn track_head(b: &Bytes, o: usize) -> Result<(u32, u32)> {
    Ok((b.u32(o)?, b.u32(o + 4)?))
}

fn parse_tag(b: &Bytes, at: usize, base: usize, nf: u16, claims: &mut Claims) -> Result<NodeTag> {
    let flag = b.u32(at)?;
    if flag & srt::RESERVED != 0 {
        return Err(Error::InvalidField {
            what: "JointAnm tag flag",
            value: flag as u64,
        });
    }
    let mut o = at + 4;
    let mut tag = NodeTag {
        flag,
        trans: None,
        rot: None,
        scale: None,
    };
    let limit = b.data.len();
    if flag & srt::IDENTITY == 0 {
        if flag & (srt::IDENTITY_T | srt::BASE_T) == 0 {
            let mut t = Vec::with_capacity(3);
            for cbit in [srt::CONST_TX, srt::CONST_TY, srt::CONST_TZ] {
                if flag & cbit != 0 {
                    t.push(TransTrack::Const(b.i32(o)?));
                    o += 4;
                } else {
                    let (w, offset) = track_head(b, o)?;
                    o += 8;
                    let info = TrackInfo::parse(w, false)?;
                    let n = info.count(nf)?;
                    let d = end_of(base, offset as usize)?;
                    let size = if info.fx16 { 2 } else { 4 };
                    let len = array_len(n, size, limit, "translation data")?;
                    let raw = b.slice(d, len)?;
                    claims.claim(d, len);
                    let data = if info.fx16 {
                        FxArray::Fx16(
                            raw.chunks_exact(2)
                                .map(|c| i16::from_le_bytes([c[0], c[1]]))
                                .collect(),
                        )
                    } else {
                        FxArray::Fx32(
                            raw.chunks_exact(4)
                                .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                                .collect(),
                        )
                    };
                    t.push(TransTrack::Anim { info, offset, data });
                }
            }
            tag.trans = Some(t.try_into().unwrap());
        }
        if flag & (srt::IDENTITY_R | srt::BASE_R) == 0 {
            if flag & srt::CONST_R != 0 {
                let v = b.u32(o)?;
                if v > 0xFFFF {
                    return Err(Error::InvalidField {
                        what: "constant RotIdx",
                        value: v as u64,
                    });
                }
                tag.rot = Some(RotTrack::Const(v));
                o += 4;
            } else {
                let (w, offset) = track_head(b, o)?;
                o += 8;
                let info = TrackInfo::parse(w, true)?;
                let n = info.count(nf)?;
                let d = end_of(base, offset as usize)?;
                let len = array_len(n, 2, limit, "rotation indices")?;
                let raw = b.slice(d, len)?;
                claims.claim(d, len);
                let idx = raw
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect();
                tag.rot = Some(RotTrack::Anim { info, offset, idx });
            }
        }
        if flag & (srt::IDENTITY_S | srt::BASE_S) == 0 {
            let mut s = Vec::with_capacity(3);
            for cbit in [srt::CONST_SX, srt::CONST_SY, srt::CONST_SZ] {
                if flag & cbit != 0 {
                    s.push(ScaleTrack::Const {
                        scale: b.i32(o)?,
                        inv: b.i32(o + 4)?,
                    });
                } else {
                    let (w, offset) = track_head(b, o)?;
                    let info = TrackInfo::parse(w, false)?;
                    let n = info.count(nf)?;
                    let d = end_of(base, offset as usize)?;
                    let size = if info.fx16 { 4 } else { 8 };
                    let len = array_len(n, size, limit, "scale data")?;
                    let raw = b.slice(d, len)?;
                    claims.claim(d, len);
                    let data = if info.fx16 {
                        raw.chunks_exact(4)
                            .map(|c| {
                                [
                                    i16::from_le_bytes([c[0], c[1]]) as i32,
                                    i16::from_le_bytes([c[2], c[3]]) as i32,
                                ]
                            })
                            .collect()
                    } else {
                        raw.chunks_exact(8)
                            .map(|c| {
                                [
                                    i32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                                    i32::from_le_bytes([c[4], c[5], c[6], c[7]]),
                                ]
                            })
                            .collect()
                    };
                    s.push(ScaleTrack::Anim { info, offset, data });
                }
                o += 8;
            }
            tag.scale = Some(s.try_into().unwrap());
        }
    }
    claims.claim(at, o - at);
    Ok(tag)
}

fn write_tag(c: &mut Canvas, at: usize, base: usize, tag: &NodeTag) -> Result<()> {
    c.u32(at, tag.flag)?;
    let mut o = at + 4;
    if let Some(t) = &tag.trans {
        for tr in t {
            match tr {
                TransTrack::Const(v) => {
                    c.u32(o, *v as u32)?;
                    o += 4;
                }
                TransTrack::Anim { info, offset, data } => {
                    c.u32(o, info.word())?;
                    c.u32(o + 4, *offset)?;
                    o += 8;
                    let d = base + *offset as usize;
                    match data {
                        FxArray::Fx16(v) => {
                            for (k, x) in v.iter().enumerate() {
                                c.u16(d + 2 * k, *x as u16)?;
                            }
                        }
                        FxArray::Fx32(v) => {
                            for (k, x) in v.iter().enumerate() {
                                c.u32(d + 4 * k, *x as u32)?;
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(r) = &tag.rot {
        match r {
            RotTrack::Const(v) => {
                c.u32(o, *v)?;
                o += 4;
            }
            RotTrack::Anim { info, offset, idx } => {
                c.u32(o, info.word())?;
                c.u32(o + 4, *offset)?;
                o += 8;
                let d = base + *offset as usize;
                for (k, x) in idx.iter().enumerate() {
                    c.u16(d + 2 * k, *x)?;
                }
            }
        }
    }
    if let Some(s) = &tag.scale {
        for sc in s {
            match sc {
                ScaleTrack::Const { scale, inv } => {
                    c.u32(o, *scale as u32)?;
                    c.u32(o + 4, *inv as u32)?;
                }
                ScaleTrack::Anim { info, offset, data } => {
                    c.u32(o, info.word())?;
                    c.u32(o + 4, *offset)?;
                    let d = base + *offset as usize;
                    for (k, p) in data.iter().enumerate() {
                        if info.fx16 {
                            c.u16(d + 4 * k, p[0] as u16)?;
                            c.u16(d + 4 * k + 2, p[1] as u16)?;
                        } else {
                            c.u32(d + 8 * k, p[0] as u32)?;
                            c.u32(d + 8 * k + 4, p[1] as u32)?;
                        }
                    }
                }
            }
            o += 8;
        }
    }
    Ok(())
}

impl Anim for JntAnm {
    const FILE_SIG: [u8; 4] = *b"BCA0";
    const BLOCK_KIND: [u8; 4] = *b"JNT0";
    const CATEGORY0: u8 = b'J';
    const CATEGORY1: [u8; 2] = *b"CA";
}

impl Codec for JntAnm {
    fn parse(b: &Bytes, at: usize, claims: &mut Claims) -> Result<Self> {
        let header = AnmHeader::parse(b, at, Self::CATEGORY0, &Self::CATEGORY1)?;
        let num_frame = b.u16(at + 4)?;
        let num_node = b.u16(at + 6)? as usize;
        let flag = b.u32(at + 8)?;
        let ofs_rot3 = b.u32(at + 12)?;
        let ofs_rot5 = b.u32(at + 16)?;
        if flag & !0x3 != 0 {
            return Err(Error::InvalidField {
                what: "JointAnm flag",
                value: flag as u64,
            });
        }
        let tag_table = array_len(num_node, 2, b.data.len(), "ofsTag")?;
        claims.claim(at, 20 + tag_table);
        let mut ofs_tag = Vec::with_capacity(num_node);
        let mut tags = Vec::with_capacity(num_node);
        for i in 0..num_node {
            let o = b.u16(at + 20 + 2 * i)?;
            ofs_tag.push(o);
            tags.push(parse_tag(b, at + o as usize, at, num_frame, claims)?);
        }
        let (mut n3, mut n5, mut p3, mut p5) = (0usize, 0usize, 0usize, 0usize);
        for t in &tags {
            for r in t.rot_indices() {
                if r & RIDX_PACKED != 0 {
                    let i = (r & 0x3FFF) as usize + 1;
                    if r & RIDX_PIVOT != 0 {
                        p3 = p3.max(i);
                    } else {
                        p5 = p5.max(i);
                    }
                    continue;
                }
                let i = (r & !RIDX_PIVOT) as usize + 1;
                if r & RIDX_PIVOT != 0 {
                    n3 = n3.max(i);
                } else {
                    n5 = n5.max(i);
                }
            }
        }
        // Packed and unpacked rotations would share a table offset.
        if (p3 > 0 && n3 > 0) || (p5 > 0 && n5 > 0) {
            return Err(Error::Malformed(
                "packed and 6/10-byte rotations share a table".into(),
            ));
        }
        let limit = b.data.len();
        let words =
            |o: u32, n: usize, what: &'static str, claims: &mut Claims| -> Result<Vec<u32>> {
                let at0 = end_of(at, o as usize)?;
                let raw = b.slice(at0, array_len(n, 4, limit, what)?)?;
                claims.claim(at0, raw.len());
                Ok(raw
                    .chunks_exact(4)
                    .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    .collect())
            };
        let packed3 = words(ofs_rot3, p3, "packed rot3", claims)?;
        if packed3.iter().any(|w| (w >> 22) & 0xF > 8) {
            return Err(Error::Malformed(
                "packed rot3 pivot element beyond 8".into(),
            ));
        }
        let packed5 = words(ofs_rot5, p5, "packed rot5", claims)?;
        let r3 = end_of(at, ofs_rot3 as usize)?;
        let raw = b.slice(r3, array_len(n3, 6, limit, "rot3")?)?;
        claims.claim(r3, raw.len());
        let mut rot3 = Vec::with_capacity(n3);
        for c in raw.chunks_exact(6) {
            let r = Rot3 {
                info: u16::from_le_bytes([c[0], c[1]]),
                a: i16::from_le_bytes([c[2], c[3]]),
                b: i16::from_le_bytes([c[4], c[5]]),
            };
            if r.info & !0x7F != 0 || r.info & 0xF > 8 {
                return Err(Error::InvalidField {
                    what: "rot3 pivot info",
                    value: r.info as u64,
                });
            }
            rot3.push(r);
        }
        let r5 = end_of(at, ofs_rot5 as usize)?;
        let raw = b.slice(r5, array_len(n5, 10, limit, "rot5")?)?;
        claims.claim(r5, raw.len());
        let rot5 = raw
            .chunks_exact(10)
            .map(|c| {
                let mut w = [0u16; 5];
                for (k, v) in w.iter_mut().enumerate() {
                    *v = u16::from_le_bytes([c[2 * k], c[2 * k + 1]]);
                }
                Rot5(w)
            })
            .collect();
        Ok(Self {
            header,
            num_frame,
            flag,
            ofs_rot3,
            ofs_rot5,
            ofs_tag,
            tags,
            rot3,
            rot5,
            packed3,
            packed5,
        })
    }

    fn write(&self, c: &mut Canvas, at: usize) -> Result<()> {
        if self.ofs_tag.len() != self.tags.len() || self.tags.len() > u16::MAX as usize {
            return Err(Error::Malformed("ofsTag count disagrees with tags".into()));
        }
        self.header.write(c, at)?;
        c.u16(at + 4, self.num_frame)?;
        c.u16(at + 6, self.tags.len() as u16)?;
        c.u32(at + 8, self.flag)?;
        c.u32(at + 12, self.ofs_rot3)?;
        c.u32(at + 16, self.ofs_rot5)?;
        for (i, (o, tag)) in self.ofs_tag.iter().zip(&self.tags).enumerate() {
            c.u16(at + 20 + 2 * i, *o)?;
            write_tag(c, at + *o as usize, at, tag)?;
        }
        let r3 = at + self.ofs_rot3 as usize;
        for (k, r) in self.rot3.iter().enumerate() {
            c.u16(r3 + 6 * k, r.info)?;
            c.u16(r3 + 6 * k + 2, r.a as u16)?;
            c.u16(r3 + 6 * k + 4, r.b as u16)?;
        }
        let r5 = at + self.ofs_rot5 as usize;
        for (k, r) in self.rot5.iter().enumerate() {
            for (j, w) in r.0.iter().enumerate() {
                c.u16(r5 + 10 * k + 2 * j, *w)?;
            }
        }
        for (k, w) in self.packed3.iter().enumerate() {
            c.u32(r3 + 4 * k, *w)?;
        }
        for (k, w) in self.packed5.iter().enumerate() {
            c.u32(r5 + 4 * k, *w)?;
        }
        Ok(())
    }
}
