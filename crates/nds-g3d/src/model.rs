//! The `MDL0` block: a set of models, each with info, nodes, SBC, materials, shapes and
//! envelope matrices.
//!
//! Source: G3D_BinaryFormat §3.2.1 (tables 3-5 to 3-19) and `res_struct.h`
//! (`NNSG3dResMdlSet`, `NNSG3dResMdl`, `NNSG3dResMdlInfo`, `NNSG3dResNodeInfo`,
//! `NNSG3dResNodeData`, `NNSG3dSRTFlag`, `NNSG3dResMat`, `NNSG3dResMatData`,
//! `NNSG3dMatFlag`, `NNSG3dResShp`, `NNSG3dResShpData`, `NNSG3dShpFlag`,
//! `NNSG3dResEvpMtx`).
//!
//! Offsets: model offsets in the model-set dictionary are relative to the block start;
//! `ofsSbc`/`ofsMat`/`ofsShp`/`ofsEvpMtx` to the model; node offsets to the node info;
//! material offsets to the material set; shape offsets to the shape set; a shape's
//! `ofsDL` to the shape header.
//!
//! Every item is parsed from the bytes between its offset and the next item's offset.
//! Bytes left over after an item's typed content are kept as its `pad`, so writes are
//! exact while the layout stays sequential.
#[allow(unused_imports)]
use crate::prelude::*;
use crate::dict::ResDict;
use crate::gx::DisplayList;
use crate::sbc::Sbc;
use crate::{put16, put32, Error, Reader, Result};

/// Split `[first, end)` into items starting at `offsets`, which must begin at `first` and
/// increase strictly.
fn spans(
    offsets: &[usize],
    first: usize,
    end: usize,
    what: &'static str,
    base: usize,
) -> Result<Vec<(usize, usize)>> {
    let mut out = Vec::with_capacity(offsets.len());
    for (i, &o) in offsets.iter().enumerate() {
        let want_min = if i == 0 {
            first
        } else {
            out.last().map(|s: &(usize, usize)| s.0 + 1).unwrap()
        };
        if (i == 0 && o != first) || o < want_min || o > end {
            return Err(Error::invalid(what, base, o as u64));
        }
        if let Some(last) = out.last_mut() {
            last.1 = o;
        }
        out.push((o, end));
    }
    Ok(out)
}

/// `MDL0`: the model set.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSet {
    /// Model-name dictionary; data words are rewritten on write.
    pub dict: ResDict,
    pub models: Vec<Model>,
    /// Bytes after the last model and before the block end.
    pub pad: Vec<u8>,
}

impl ModelSet {
    /// Parse the block, `data` starting at its `MDL0` header and `size` bytes long.
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::parse_layout(data, ModelLayout::Current)
    }

    /// [`ModelSet::parse`] reading every model with `layout`.
    pub fn parse_layout(data: &[u8], layout: ModelLayout) -> Result<Self> {
        let r = Reader::new(data);
        let size = r.u32(4)? as usize;
        if size != data.len() {
            return Err(Error::invalid("MDL0 size", 4, size as u64));
        }
        let dict = ResDict::parse_at(data, 8)?;
        if dict.size_unit != 4 {
            return Err(Error::invalid(
                "model dictionary sizeUnit",
                8,
                dict.size_unit as u64,
            ));
        }
        let first = 8 + dict.size();
        let offs: Vec<usize> = dict.entries.iter().map(|e| e.u32() as usize).collect();
        let sp = spans(&offs, first, data.len(), "model offset", 8)?;
        let mut models = Vec::new();
        let mut pad = Vec::new();
        for (i, &(s, e)) in sp.iter().enumerate() {
            let msize = r.u32(s)? as usize;
            if msize > e - s {
                return Err(Error::invalid("model size", s, msize as u64));
            }
            let mut m = Model::parse_layout(&data[s..s + msize], s, layout)?;
            if i + 1 == sp.len() {
                pad = data[s + msize..e].to_vec();
            } else {
                m.pad = data[s + msize..e].to_vec();
            }
            models.push(m);
        }
        if sp.is_empty() {
            pad = data[first..].to_vec();
        }
        Ok(Self { dict, models, pad })
    }

    /// Append the block, header included.
    pub fn write(&self, out: &mut Vec<u8>) {
        let start = out.len();
        let mut body = Vec::new();
        let first = 8 + self.dict.size();
        let mut dict = self.dict.clone();
        for (i, m) in self.models.iter().enumerate() {
            if let Some(e) = dict.entries.get_mut(i) {
                e.data = ((first + body.len()) as u32).to_le_bytes().to_vec();
            }
            m.write(&mut body);
            body.extend_from_slice(&m.pad);
        }
        body.extend_from_slice(&self.pad);
        out.extend_from_slice(b"MDL0");
        put32(out, (first + body.len()) as u32);
        dict.write(out);
        out.extend_from_slice(&body);
        debug_assert_eq!(out.len() - start, first + body.len());
    }

    /// Model by name.
    pub fn model(&self, name: &str) -> Option<&Model> {
        let n = crate::ResName::new(name)?;
        self.dict.find(&n).and_then(|i| self.models.get(i))
    }
}

/// `NNSG3dResMdlInfo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModelInfo {
    pub sbc_type: u8,
    /// 0: standard, 1: Maya segment scale compensate, 2: Softimage classic scale off.
    pub scaling_rule: u8,
    /// 0: Maya, 1: Softimage|3D, 2: 3ds Max, 3: Softimage|XSI.
    pub tex_mtx_mode: u8,
    pub num_node: u8,
    pub num_mat: u8,
    pub num_shp: u8,
    pub first_unused_mtx_stack_id: u8,
    pub dummy: u8,
    pub pos_scale: i32,
    pub inv_pos_scale: i32,
    pub num_vertex: u16,
    pub num_polygon: u16,
    pub num_triangle: u16,
    pub num_quad: u16,
    pub box_xyz: [i16; 3],
    pub box_whd: [i16; 3],
    pub box_pos_scale: i32,
    pub box_inv_pos_scale: i32,
}

/// Size of `NNSG3dResMdlInfo`.
pub const MODEL_INFO_SIZE: usize = 44;
/// Offset of the node info within a model (5 offset words + info).
pub const NODE_INFO_OFFSET: usize = 20 + MODEL_INFO_SIZE;

/// How a model lays out its header.
///
/// [`ModelLayout::Version1`] is corpus-derived (files whose G3D file header stores
/// version 1): the model header has four offset words (`size`, `ofsSbc`, `ofsMat`,
/// `ofsShp`; no envelope matrices), and the model info ends after `boxWHD` (no
/// `boxPosScale`/`boxInvPosScale`), so the node info starts 52 bytes in. Everything
/// after that is read as in the current layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModelLayout {
    /// `NNSG3dResMdl` as documented: five offset words and the 44-byte model info.
    #[default]
    Current,
    /// The version 1 layout described above.
    Version1,
}

impl ModelLayout {
    /// Offset words in the model header.
    fn offset_words(self) -> usize {
        match self {
            Self::Current => 5,
            Self::Version1 => 4,
        }
    }

    /// Bytes of model info.
    fn info_size(self) -> usize {
        match self {
            Self::Current => MODEL_INFO_SIZE,
            Self::Version1 => MODEL_INFO_SIZE - 8,
        }
    }

    /// Offset of the node info within a model.
    pub fn node_info_offset(self) -> usize {
        4 * self.offset_words() + self.info_size()
    }
}

impl ModelInfo {
    fn parse(r: &Reader, o: usize, layout: ModelLayout) -> Result<Self> {
        let b = r.bytes(o, layout.info_size())?;
        let rr = Reader::new(b);
        let v1 = layout == ModelLayout::Version1;
        Ok(Self {
            sbc_type: b[0],
            scaling_rule: b[1],
            tex_mtx_mode: b[2],
            num_node: b[3],
            num_mat: b[4],
            num_shp: b[5],
            first_unused_mtx_stack_id: b[6],
            dummy: b[7],
            pos_scale: rr.i32(8)?,
            inv_pos_scale: rr.i32(12)?,
            num_vertex: rr.u16(16)?,
            num_polygon: rr.u16(18)?,
            num_triangle: rr.u16(20)?,
            num_quad: rr.u16(22)?,
            box_xyz: [rr.i16(24)?, rr.i16(26)?, rr.i16(28)?],
            box_whd: [rr.i16(30)?, rr.i16(32)?, rr.i16(34)?],
            box_pos_scale: if v1 { 0 } else { rr.i32(36)? },
            box_inv_pos_scale: if v1 { 0 } else { rr.i32(40)? },
        })
    }

    fn write(&self, out: &mut Vec<u8>, layout: ModelLayout) {
        out.extend_from_slice(&[
            self.sbc_type,
            self.scaling_rule,
            self.tex_mtx_mode,
            self.num_node,
            self.num_mat,
            self.num_shp,
            self.first_unused_mtx_stack_id,
            self.dummy,
        ]);
        put32(out, self.pos_scale as u32);
        put32(out, self.inv_pos_scale as u32);
        for v in [
            self.num_vertex,
            self.num_polygon,
            self.num_triangle,
            self.num_quad,
        ] {
            put16(out, v);
        }
        for v in self.box_xyz.iter().chain(&self.box_whd) {
            put16(out, *v as u16);
        }
        if layout == ModelLayout::Current {
            put32(out, self.box_pos_scale as u32);
            put32(out, self.box_inv_pos_scale as u32);
        }
    }
}

pub const SRTFLAG_TRANS_ZERO: u16 = 0x0001;
pub const SRTFLAG_ROT_ZERO: u16 = 0x0002;
pub const SRTFLAG_SCALE_ONE: u16 = 0x0004;
pub const SRTFLAG_PIVOT_EXIST: u16 = 0x0008;
pub const SRTFLAG_IDXPIVOT_MASK: u16 = 0x00f0;
pub const SRTFLAG_PIVOT_MINUS: u16 = 0x0100;
pub const SRTFLAG_SIGN_REVC: u16 = 0x0200;
pub const SRTFLAG_SIGN_REVD: u16 = 0x0400;
pub const SRTFLAG_IDXMTXSTACK_MASK: u16 = 0xf800;

/// Stored rotation of a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeRot {
    /// `_01, _02, _10, _11, _12, _20, _21, _22` (with `_00` in [`NodeData::m00`]).
    Full([i16; 8]),
    /// Compressed form around a ±1 pivot element (`A`, `B`).
    Pivot { a: i16, b: i16 },
}

/// `NNSG3dResNodeData`: a node's rest SRT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeData {
    pub flag: u16,
    /// `_00` of the rotation matrix; present in every node.
    pub m00: i16,
    pub trans: Option<[i32; 3]>,
    pub rot: Option<NodeRot>,
    /// `(Sx, Sy, Sz)` and `(InvSx, InvSy, InvSz)`.
    pub scale: Option<([i32; 3], [i32; 3])>,
    pub pad: Vec<u8>,
}

impl NodeData {
    fn parse(d: &[u8], base: usize) -> Result<Self> {
        let r = Reader::new(d);
        let flag = r.u16(0)?;
        let m00 = r.i16(2)?;
        let mut p = 4;
        let trans = if flag & SRTFLAG_TRANS_ZERO == 0 {
            p += 12;
            Some([r.i32(p - 12)?, r.i32(p - 8)?, r.i32(p - 4)?])
        } else {
            None
        };
        let rot = if flag & SRTFLAG_ROT_ZERO != 0 {
            None
        } else if flag & SRTFLAG_PIVOT_EXIST != 0 {
            p += 4;
            Some(NodeRot::Pivot {
                a: r.i16(p - 4)?,
                b: r.i16(p - 2)?,
            })
        } else {
            let mut m = [0i16; 8];
            for (k, v) in m.iter_mut().enumerate() {
                *v = r.i16(p + 2 * k)?;
            }
            p += 16;
            Some(NodeRot::Full(m))
        };
        let scale = if flag & SRTFLAG_SCALE_ONE == 0 {
            let mut s = [0i32; 3];
            let mut inv = [0i32; 3];
            for k in 0..3 {
                s[k] = r.i32(p + 4 * k)?;
                inv[k] = r.i32(p + 12 + 4 * k)?;
            }
            p += 24;
            Some((s, inv))
        } else {
            None
        };
        if p > d.len() {
            return Err(Error::Truncated {
                what: "node data",
                offset: base,
                need: p,
                have: d.len(),
            });
        }
        if flag & SRTFLAG_PIVOT_EXIST != 0 && ((flag & SRTFLAG_IDXPIVOT_MASK) >> 4) > 8 {
            return Err(Error::invalid("node pivot index", base, flag as u64));
        }
        Ok(Self {
            flag,
            m00,
            trans,
            rot,
            scale,
            pad: d[p..].to_vec(),
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        put16(out, self.flag);
        put16(out, self.m00 as u16);
        if let Some(t) = self.trans {
            for v in t {
                put32(out, v as u32);
            }
        }
        match self.rot {
            Some(NodeRot::Full(m)) => {
                for v in m {
                    put16(out, v as u16);
                }
            }
            Some(NodeRot::Pivot { a, b }) => {
                put16(out, a as u16);
                put16(out, b as u16);
            }
            None => {}
        }
        if let Some((s, inv)) = self.scale {
            for v in s.iter().chain(&inv) {
                put32(out, *v as u32);
            }
        }
        out.extend_from_slice(&self.pad);
    }

    /// Translation (0 when omitted).
    pub fn translation(&self) -> [f64; 3] {
        self.trans.map(|t| t.map(crate::fx32)).unwrap_or([0.0; 3])
    }

    /// Scale (1 when omitted).
    pub fn scale(&self) -> [f64; 3] {
        self.scale
            .map(|(s, _)| s.map(crate::fx32))
            .unwrap_or([1.0; 3])
    }

    /// The rotation matrix `_rc` (row r, column c) as stored, decompressing the pivot form
    /// (G3D_BinaryFormat §3.2.1.4: the 2×2 minor around the pivot is `[A B; C D]` with
    /// `C = ±B`, `D = ±A`).
    pub fn rotation(&self) -> [[f64; 3]; 3] {
        let f = crate::fx16;
        match self.rot {
            None => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            Some(NodeRot::Full(m)) => [
                [f(self.m00), f(m[0]), f(m[1])],
                [f(m[2]), f(m[3]), f(m[4])],
                [f(m[5]), f(m[6]), f(m[7])],
            ],
            Some(NodeRot::Pivot { a, b }) => {
                let pivot = ((self.flag & SRTFLAG_IDXPIVOT_MASK) >> 4) as usize;
                let (pr, pc) = (pivot / 3, pivot % 3);
                let mut m = [[0.0; 3]; 3];
                m[pr][pc] = if self.flag & SRTFLAG_PIVOT_MINUS != 0 {
                    -1.0
                } else {
                    1.0
                };
                let rows: Vec<usize> = (0..3).filter(|&x| x != pr).collect();
                let cols: Vec<usize> = (0..3).filter(|&x| x != pc).collect();
                let (a, b) = (f(a), f(b));
                let c = if self.flag & SRTFLAG_SIGN_REVC != 0 {
                    -b
                } else {
                    b
                };
                let d = if self.flag & SRTFLAG_SIGN_REVD != 0 {
                    -a
                } else {
                    a
                };
                m[rows[0]][cols[0]] = a;
                m[rows[0]][cols[1]] = b;
                m[rows[1]][cols[0]] = c;
                m[rows[1]][cols[1]] = d;
                m
            }
        }
    }
}

/// `NNSG3dResNodeInfo`: node dictionary plus node data.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeSet {
    pub dict: ResDict,
    pub nodes: Vec<NodeData>,
}

/// One material (`NNSG3dResMatData`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Material {
    pub item_tag: u16,
    pub diff_amb: u32,
    pub spec_emi: u32,
    pub poly_attr: u32,
    pub poly_attr_mask: u32,
    pub tex_image_param: u32,
    pub tex_image_param_mask: u32,
    pub tex_pltt_base: u16,
    pub flag: u16,
    pub orig_width: u16,
    pub orig_height: u16,
    pub mag_w: i32,
    pub mag_h: i32,
    pub scale_st: Option<[i32; 2]>,
    /// `rotSin`, `rotCos` as fx16 (the header's layout; the PDF's pseudo-struct says fx32,
    /// but material `size` fields confirm 4 bytes).
    pub rot: Option<[i16; 2]>,
    pub trans_st: Option<[i32; 2]>,
    pub effect_mtx: Option<[i32; 16]>,
    /// Bytes after the typed content and before the next material.
    pub pad: Vec<u8>,
}

pub const MATFLAG_TEXMTX_USE: u16 = 0x0001;
pub const MATFLAG_TEXMTX_SCALEONE: u16 = 0x0002;
pub const MATFLAG_TEXMTX_ROTZERO: u16 = 0x0004;
pub const MATFLAG_TEXMTX_TRANSZERO: u16 = 0x0008;
pub const MATFLAG_ORIGWH_SAME: u16 = 0x0010;
pub const MATFLAG_WIREFRAME: u16 = 0x0020;
pub const MATFLAG_DIFFUSE: u16 = 0x0040;
pub const MATFLAG_AMBIENT: u16 = 0x0080;
pub const MATFLAG_VTXCOLOR: u16 = 0x0100;
pub const MATFLAG_SPECULAR: u16 = 0x0200;
pub const MATFLAG_EMISSION: u16 = 0x0400;
pub const MATFLAG_SHININESS: u16 = 0x0800;
pub const MATFLAG_TEXPLTTBASE: u16 = 0x1000;
pub const MATFLAG_EFFECTMTX: u16 = 0x2000;

const MAT_BASE_SIZE: usize = 44;

impl Material {
    fn parse(d: &[u8], base: usize) -> Result<Self> {
        let r = Reader::new(d);
        let item_tag = r.u16(0)?;
        let size = r.u16(2)? as usize;
        if item_tag != 0 {
            return Err(Error::invalid("material itemTag", base, item_tag as u64));
        }
        let flag = r.u16(30)?;
        let mut p = MAT_BASE_SIZE;
        let pair = |p: &mut usize| -> Result<[i32; 2]> {
            *p += 8;
            Ok([r.i32(*p - 8)?, r.i32(*p - 4)?])
        };
        let scale_st = if flag & MATFLAG_TEXMTX_SCALEONE == 0 {
            Some(pair(&mut p)?)
        } else {
            None
        };
        let rot = if flag & MATFLAG_TEXMTX_ROTZERO == 0 {
            p += 4;
            Some([r.i16(p - 4)?, r.i16(p - 2)?])
        } else {
            None
        };
        let trans_st = if flag & MATFLAG_TEXMTX_TRANSZERO == 0 {
            Some(pair(&mut p)?)
        } else {
            None
        };
        let effect_mtx = if flag & MATFLAG_EFFECTMTX != 0 {
            let mut m = [0i32; 16];
            for (k, v) in m.iter_mut().enumerate() {
                *v = r.i32(p + 4 * k)?;
            }
            p += 64;
            Some(m)
        } else {
            None
        };
        if size != p {
            return Err(Error::invalid("material size", base + 2, size as u64));
        }
        if p > d.len() {
            return Err(Error::Truncated {
                what: "material",
                offset: base,
                need: p,
                have: d.len(),
            });
        }
        Ok(Self {
            item_tag,
            diff_amb: r.u32(4)?,
            spec_emi: r.u32(8)?,
            poly_attr: r.u32(12)?,
            poly_attr_mask: r.u32(16)?,
            tex_image_param: r.u32(20)?,
            tex_image_param_mask: r.u32(24)?,
            tex_pltt_base: r.u16(28)?,
            flag,
            orig_width: r.u16(32)?,
            orig_height: r.u16(34)?,
            mag_w: r.i32(36)?,
            mag_h: r.i32(40)?,
            scale_st,
            rot,
            trans_st,
            effect_mtx,
            pad: d[p..].to_vec(),
        })
    }

    /// Size of the typed content (the `size` field).
    pub fn size(&self) -> usize {
        MAT_BASE_SIZE
            + 8 * (self.scale_st.is_some() as usize + self.trans_st.is_some() as usize)
            + 4 * self.rot.is_some() as usize
            + if self.effect_mtx.is_some() { 64 } else { 0 }
    }

    fn write(&self, out: &mut Vec<u8>) {
        put16(out, self.item_tag);
        put16(out, self.size() as u16);
        for v in [
            self.diff_amb,
            self.spec_emi,
            self.poly_attr,
            self.poly_attr_mask,
            self.tex_image_param,
            self.tex_image_param_mask,
        ] {
            put32(out, v);
        }
        put16(out, self.tex_pltt_base);
        put16(out, self.flag);
        put16(out, self.orig_width);
        put16(out, self.orig_height);
        put32(out, self.mag_w as u32);
        put32(out, self.mag_h as u32);
        if let Some(p) = self.scale_st {
            put32(out, p[0] as u32);
            put32(out, p[1] as u32);
        }
        if let Some(p) = self.rot {
            put16(out, p[0] as u16);
            put16(out, p[1] as u16);
        }
        if let Some(p) = self.trans_st {
            put32(out, p[0] as u32);
            put32(out, p[1] as u32);
        }
        if let Some(m) = self.effect_mtx {
            for v in m {
                put32(out, v as u32);
            }
        }
        out.extend_from_slice(&self.pad);
    }

    /// Diffuse color (BGR555) from `diffAmb`.
    pub fn diffuse(&self) -> u16 {
        (self.diff_amb & 0x7fff) as u16
    }

    /// Ambient color (BGR555).
    pub fn ambient(&self) -> u16 {
        ((self.diff_amb >> 16) & 0x7fff) as u16
    }

    /// Polygon alpha (0..=31) from `polyAttr`.
    pub fn alpha(&self) -> u8 {
        ((self.poly_attr >> 16) & 0x1f) as u8
    }
}

/// `NNSG3dResMat`: material set with the texture/palette → material-ID dictionaries.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialSet {
    pub dict: ResDict,
    /// Texture name → `(offset u16, numIdx u8, flag u8)` into `mat_idx_data`.
    pub dict_tex_to_mat: ResDict,
    /// Palette name → `(offset u16, numIdx u8, flag u8)`.
    pub dict_pltt_to_mat: ResDict,
    /// `matIdxData` plus its 4-byte alignment padding, as stored.
    pub mat_idx_data: Vec<u8>,
    pub materials: Vec<Material>,
}

impl MaterialSet {
    fn parse(d: &[u8], base: usize) -> Result<Self> {
        let r = Reader::new(d);
        let ofs_tex = r.u16(0)? as usize;
        let ofs_pltt = r.u16(2)? as usize;
        let dict = ResDict::parse_at(d, 4)?;
        if ofs_tex != 4 + dict.size() {
            return Err(Error::invalid("ofsDictTexToMatList", base, ofs_tex as u64));
        }
        let dict_tex_to_mat = ResDict::parse_at(d, ofs_tex)?;
        if ofs_pltt != ofs_tex + dict_tex_to_mat.size() {
            return Err(Error::invalid(
                "ofsDictPlttToMatList",
                base + 2,
                ofs_pltt as u64,
            ));
        }
        let dict_pltt_to_mat = ResDict::parse_at(d, ofs_pltt)?;
        let idx_start = ofs_pltt + dict_pltt_to_mat.size();
        let offs: Vec<usize> = dict.entries.iter().map(|e| e.u32() as usize).collect();
        let first = offs.first().copied().unwrap_or(d.len());
        if first < idx_start || first > d.len() {
            return Err(Error::invalid("material offset", base, first as u64));
        }
        let mat_idx_data = d[idx_start..first].to_vec();
        // index lists must lie inside matIdxData
        for e in dict_tex_to_mat
            .entries
            .iter()
            .chain(&dict_pltt_to_mat.entries)
        {
            let o = e.u16_at(0) as usize;
            let n = e.data[2] as usize;
            if o < idx_start || o + n > first {
                return Err(Error::invalid("material index list", base, o as u64));
            }
        }
        let sp = spans(&offs, first, d.len(), "material offset", base)?;
        let mut materials = Vec::new();
        for (s, e) in sp {
            materials.push(Material::parse(&d[s..e], base + s)?);
        }
        Ok(Self {
            dict,
            dict_tex_to_mat,
            dict_pltt_to_mat,
            mat_idx_data,
            materials,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        let ofs_tex = 4 + self.dict.size();
        let ofs_pltt = ofs_tex + self.dict_tex_to_mat.size();
        let idx_start = ofs_pltt + self.dict_pltt_to_mat.size();
        let mut body = Vec::new();
        let mut dict = self.dict.clone();
        let first = idx_start + self.mat_idx_data.len();
        for (i, m) in self.materials.iter().enumerate() {
            if let Some(e) = dict.entries.get_mut(i) {
                e.data = ((first + body.len()) as u32).to_le_bytes().to_vec();
            }
            m.write(&mut body);
        }
        put16(out, ofs_tex as u16);
        put16(out, ofs_pltt as u16);
        dict.write(out);
        self.dict_tex_to_mat.write(out);
        self.dict_pltt_to_mat.write(out);
        out.extend_from_slice(&self.mat_idx_data);
        out.extend_from_slice(&body);
    }

    /// Material IDs listed for a texture (or palette) dictionary entry.
    fn ids(&self, e: &crate::DictEntry) -> Vec<u8> {
        let idx_start =
            4 + self.dict.size() + self.dict_tex_to_mat.size() + self.dict_pltt_to_mat.size();
        let o = (e.u16_at(0) as usize).saturating_sub(idx_start);
        let n = e.data[2] as usize;
        self.mat_idx_data
            .get(o..o + n)
            .map(|s| s.to_vec())
            .unwrap_or_default()
    }

    /// For each material, the names of the texture and palette bound to it by the
    /// texture→material and palette→material dictionaries.
    pub fn bindings(&self) -> Vec<(Option<crate::ResName>, Option<crate::ResName>)> {
        let mut out = vec![(None, None); self.materials.len()];
        for e in &self.dict_tex_to_mat.entries {
            for id in self.ids(e) {
                if let Some(b) = out.get_mut(id as usize) {
                    b.0 = Some(e.name);
                }
            }
        }
        for e in &self.dict_pltt_to_mat.entries {
            for id in self.ids(e) {
                if let Some(b) = out.get_mut(id as usize) {
                    b.1 = Some(e.name);
                }
            }
        }
        out
    }
}

pub const SHPFLAG_USE_NORMAL: u32 = 0x01;
pub const SHPFLAG_USE_COLOR: u32 = 0x02;
pub const SHPFLAG_USE_TEXCOORD: u32 = 0x04;
pub const SHPFLAG_USE_RESTOREMTX: u32 = 0x08;

/// One shape (`NNSG3dResShpData`) with its display list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shape {
    pub item_tag: u16,
    pub flag: u32,
    /// Header bytes past the 16 defined ones (`size` > 16).
    pub extra: Vec<u8>,
    pub dl: DisplayList,
    /// Bytes after this shape's display list and before the next one (or the set end).
    pub dl_pad: Vec<u8>,
}

/// `NNSG3dResShp`.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeSet {
    pub dict: ResDict,
    pub shapes: Vec<Shape>,
}

impl ShapeSet {
    fn parse(d: &[u8], base: usize) -> Result<Self> {
        let r = Reader::new(d);
        let dict = ResDict::parse_at(d, 0)?;
        let first = dict.size();
        let offs: Vec<usize> = dict.entries.iter().map(|e| e.u32() as usize).collect();
        let mut pos = first;
        let mut hdrs = Vec::new();
        for (i, &o) in offs.iter().enumerate() {
            if o != pos {
                return Err(Error::invalid("shape offset", base + 8 + 4 * i, o as u64));
            }
            let tag = r.u16(o)?;
            let size = r.u16(o + 2)? as usize;
            if tag != 0 {
                return Err(Error::invalid("shape itemTag", base + o, tag as u64));
            }
            if size < 16 {
                return Err(Error::invalid("shape size", base + o + 2, size as u64));
            }
            let flag = r.u32(o + 4)?;
            let ofs_dl = r.u32(o + 8)? as usize;
            let size_dl = r.u32(o + 12)? as usize;
            let extra = r.bytes(o + 16, size - 16)?.to_vec();
            hdrs.push((o, tag, flag, extra, o.checked_add(ofs_dl), size_dl));
            pos = o + size;
        }
        let mut shapes = Vec::new();
        let mut dl_pos = pos;
        for (k, (o, tag, flag, extra, dl_at, size_dl)) in hdrs.iter().cloned().enumerate() {
            let at = dl_at.ok_or(Error::invalid("shape ofsDL", base + o + 8, 0))?;
            if at != dl_pos {
                return Err(Error::invalid("shape ofsDL", base + o + 8, at as u64));
            }
            let dl = DisplayList::parse(r.bytes(at, size_dl)?, base + at)?;
            let end = at + size_dl;
            let next = hdrs.get(k + 1).and_then(|h| h.4).unwrap_or(d.len());
            if next < end || next > d.len() {
                return Err(Error::invalid("shape ofsDL", base + o + 8, next as u64));
            }
            shapes.push(Shape {
                item_tag: tag,
                flag,
                extra,
                dl,
                dl_pad: d[end..next].to_vec(),
            });
            dl_pos = next;
        }
        if hdrs.is_empty() && pos != d.len() {
            return Err(Error::invalid("shape set size", base, d.len() as u64));
        }
        Ok(Self { dict, shapes })
    }

    fn write(&self, out: &mut Vec<u8>) {
        let first = self.dict.size();
        let hdr_len: usize = self.shapes.iter().map(|s| 16 + s.extra.len()).sum();
        let mut dict = self.dict.clone();
        let mut hdrs = Vec::new();
        let mut dls = Vec::new();
        let mut hpos = first;
        for (i, s) in self.shapes.iter().enumerate() {
            if let Some(e) = dict.entries.get_mut(i) {
                e.data = (hpos as u32).to_le_bytes().to_vec();
            }
            let dl_at = first + hdr_len + dls.len();
            put16(&mut hdrs, s.item_tag);
            put16(&mut hdrs, (16 + s.extra.len()) as u16);
            put32(&mut hdrs, s.flag);
            put32(&mut hdrs, (dl_at - hpos) as u32);
            put32(&mut hdrs, s.dl.size() as u32);
            hdrs.extend_from_slice(&s.extra);
            s.dl.write(&mut dls);
            dls.extend_from_slice(&s.dl_pad);
            hpos += 16 + s.extra.len();
        }
        dict.write(out);
        out.extend_from_slice(&hdrs);
        out.extend_from_slice(&dls);
    }
}

/// `NNSG3dResEvpMtx`: inverse bind matrices of one node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvpMtx {
    /// `MtxFx43` (rows `_0x`, `_1x`, `_2x`, then the translation row `_3x`).
    pub inv_m: [i32; 12],
    /// `MtxFx33`.
    pub inv_n: [i32; 9],
}

/// Size of one [`EvpMtx`].
pub const EVP_MTX_SIZE: usize = 84;

/// One model (`NNSG3dResMdl`).
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub info: ModelInfo,
    pub nodes: NodeSet,
    pub sbc: Sbc,
    pub materials: MaterialSet,
    pub shapes: ShapeSet,
    /// Per-node inverse bind matrices; empty unless the model has weighted envelopes.
    pub evp: Vec<EvpMtx>,
    /// Bytes after the envelope matrices and before the model end.
    pub evp_pad: Vec<u8>,
    /// Bytes after the model (`size`) and before the next model; set by [`ModelSet`].
    pub pad: Vec<u8>,
    /// The header layout the model was read with (and is written with).
    pub layout: ModelLayout,
}

impl Model {
    /// Parse one model from exactly `size` bytes; `base` is used in errors.
    pub fn parse(d: &[u8], base: usize) -> Result<Self> {
        Self::parse_layout(d, base, ModelLayout::Current)
    }

    /// [`Model::parse`] with an explicit header layout.
    pub fn parse_layout(d: &[u8], base: usize, layout: ModelLayout) -> Result<Self> {
        let r = Reader::new(d);
        let size = r.u32(0)? as usize;
        let ofs_sbc = r.u32(4)? as usize;
        let ofs_mat = r.u32(8)? as usize;
        let ofs_shp = r.u32(12)? as usize;
        let ofs_evp = match layout {
            ModelLayout::Current => r.u32(16)? as usize,
            ModelLayout::Version1 => size,
        };
        let node_info = layout.node_info_offset();
        if size != d.len()
            || !(node_info <= ofs_sbc
                && ofs_sbc <= ofs_mat
                && ofs_mat <= ofs_shp
                && ofs_shp <= ofs_evp
                && ofs_evp <= size)
        {
            return Err(Error::invalid(
                "model section offsets",
                base,
                ofs_sbc as u64,
            ));
        }
        let info = ModelInfo::parse(&r, 4 * layout.offset_words(), layout)?;
        // nodes
        let nd = &d[node_info..ofs_sbc];
        let ndict = ResDict::parse_at(nd, 0)?;
        let noffs: Vec<usize> = ndict.entries.iter().map(|e| e.u32() as usize).collect();
        let sp = spans(
            &noffs,
            ndict.size(),
            nd.len(),
            "node offset",
            base + node_info,
        )?;
        let mut nodes = Vec::new();
        for (s, e) in sp {
            nodes.push(NodeData::parse(&nd[s..e], base + node_info + s)?);
        }
        if noffs.is_empty() && ndict.size() != nd.len() {
            return Err(Error::invalid(
                "node info size",
                base + node_info,
                nd.len() as u64,
            ));
        }
        let sbc = Sbc::parse(&d[ofs_sbc..ofs_mat], base + ofs_sbc)?;
        let materials = MaterialSet::parse(&d[ofs_mat..ofs_shp], base + ofs_mat)?;
        let shapes = ShapeSet::parse(&d[ofs_shp..ofs_evp], base + ofs_shp)?;
        let ev = &d[ofs_evp..size];
        let n = ev.len() / EVP_MTX_SIZE;
        let er = Reader::new(ev);
        let mut evp = Vec::with_capacity(n);
        for i in 0..n {
            let o = i * EVP_MTX_SIZE;
            let mut inv_m = [0i32; 12];
            let mut inv_n = [0i32; 9];
            for (k, v) in inv_m.iter_mut().enumerate() {
                *v = er.i32(o + 4 * k)?;
            }
            for (k, v) in inv_n.iter_mut().enumerate() {
                *v = er.i32(o + 48 + 4 * k)?;
            }
            evp.push(EvpMtx { inv_m, inv_n });
        }
        if info.num_node as usize != nodes.len()
            || info.num_mat as usize != materials.materials.len()
            || info.num_shp as usize != shapes.shapes.len()
        {
            return Err(Error::invalid(
                "model info counts",
                base + 20,
                info.num_node as u64,
            ));
        }
        Ok(Self {
            info,
            nodes: NodeSet { dict: ndict, nodes },
            sbc,
            materials,
            shapes,
            evp,
            evp_pad: ev[n * EVP_MTX_SIZE..].to_vec(),
            pad: Vec::new(),
            layout,
        })
    }

    /// Append the model (without [`Model::pad`]).
    pub fn write(&self, out: &mut Vec<u8>) {
        let mut nodes = Vec::new();
        let mut ndict = self.nodes.dict.clone();
        let nfirst = ndict.size();
        let mut nbody = Vec::new();
        for (i, n) in self.nodes.nodes.iter().enumerate() {
            if let Some(e) = ndict.entries.get_mut(i) {
                e.data = ((nfirst + nbody.len()) as u32).to_le_bytes().to_vec();
            }
            n.write(&mut nbody);
        }
        ndict.write(&mut nodes);
        nodes.extend_from_slice(&nbody);
        let mut sbc = Vec::new();
        self.sbc.write(&mut sbc);
        let mut mat = Vec::new();
        self.materials.write(&mut mat);
        let mut shp = Vec::new();
        self.shapes.write(&mut shp);
        let mut evp = Vec::new();
        for m in &self.evp {
            for v in m.inv_m.iter().chain(&m.inv_n) {
                put32(&mut evp, *v as u32);
            }
        }
        evp.extend_from_slice(&self.evp_pad);
        let ofs_sbc = self.layout.node_info_offset() + nodes.len();
        let ofs_mat = ofs_sbc + sbc.len();
        let ofs_shp = ofs_mat + mat.len();
        let ofs_evp = ofs_shp + shp.len();
        let size = ofs_evp + evp.len();
        for v in [size, ofs_sbc, ofs_mat, ofs_shp, ofs_evp]
            .into_iter()
            .take(self.layout.offset_words())
        {
            put32(out, v as u32);
        }
        self.info.write(out, self.layout);
        out.extend_from_slice(&nodes);
        out.extend_from_slice(&sbc);
        out.extend_from_slice(&mat);
        out.extend_from_slice(&shp);
        out.extend_from_slice(&evp);
    }
}
