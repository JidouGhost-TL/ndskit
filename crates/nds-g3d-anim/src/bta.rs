//! `.nsbta` texture SRT animation (`BTA0` / block `SRT0`).
//!
//! Source: `G3D_BinaryFormat.pdf` §3.7 (TexSRTAnm pseudo-struct, tables 3-46..3-49) and
//! `res_struct.h` `NNSG3dResTexSRTAnm`, `NNSG3dResDictTexSRTAnmData`, `NNSG3dTexSRTElem`:
//!
//! ```text
//! NNSG3dResAnmHeader anmHeader;  // 'M', 'TA'
//! u16 numFrame; u8 flag; u8 texMtxMode;
//! NNSG3dResDict dict;            // material -> 5 x { u32 elem; u32 ex }:
//!                                //   scaleS, scaleT, rot, transS, transT
//! u32 anmData[];
//! ```
//! `NNSG3dTexSRTElem`: bits 31–30 frame step, bit 29 CONST, bit 28 FX16 (never for rot),
//! bits 15–0 LAST_INTERP. With CONST, `ex` is the value itself (fx32 for scale and
//! translation; for rotation `cos` in the high and `sin` in the low 16 bits, both fx16);
//! otherwise `ex` is the offset of the data from the TexSRTAnm start: fx16 or fx32 values
//! for scale/translation, and one packed `cos:sin` word per stored frame for rotation.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};
use serde_json::{json, Value};

use crate::anmset::{Anim, AnimFile, AnmHeader, Codec};
use crate::dict::{DictData, ResDict};
use crate::frame::{data_count, fx, sample_i32, FrameStep};
use crate::layout::{array_len, Bytes, Canvas, Claims};

/// `NNS_G3D_TEXSRTANM_OPTION_INTERPOLATION`.
pub const OPTION_INTERPOLATION: u8 = 0x01;
/// `NNS_G3D_TEXSRTANM_OPTION_END_TO_START_INTERPOLATION`.
pub const OPTION_END_TO_START_INTERPOLATION: u8 = 0x02;

/// The five elements, in dictionary-data order.
pub const ELEMENTS: [&str; 5] = ["scale_s", "scale_t", "rot", "trans_s", "trans_t"];
const ROT: usize = 2;

const ELEM_FX16: u32 = 0x1000_0000;
const ELEM_CONST: u32 = 0x2000_0000;

/// The raw `(elem, ex)` word pairs of one material (dictionary data, 40 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexSrtEntry(pub [[u32; 2]; 5]);

impl DictData for TexSrtEntry {
    const SIZE: usize = 40;
    fn decode(b: &[u8]) -> Result<Self> {
        let mut w = [[0u32; 2]; 5];
        for (i, p) in w.iter_mut().enumerate() {
            for (j, v) in p.iter_mut().enumerate() {
                let o = 8 * i + 4 * j;
                *v = u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
            }
        }
        Ok(Self(w))
    }
    fn encode(&self, out: &mut [u8]) {
        for (i, p) in self.0.iter().enumerate() {
            for (j, v) in p.iter().enumerate() {
                let o = 8 * i + 4 * j;
                out[o..o + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
    }
}

/// The value of one element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SrtValue {
    /// CONST: `ex` as stored.
    Const(u32),
    /// fx16 values.
    Fx16 { offset: u32, data: Vec<i16> },
    /// fx32 values.
    Fx32 { offset: u32, data: Vec<i32> },
    /// Packed `cos:sin` rotation words.
    Rot { offset: u32, data: Vec<u32> },
}

/// One decoded element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SrtElem {
    pub step: FrameStep,
    /// The FX16 bit (also stored for constants).
    pub fx16: bool,
    pub last_interp: u16,
    pub value: SrtValue,
}

/// `(sin, cos)` of a packed rotation word.
pub fn sin_cos(w: u32) -> (i32, i32) {
    ((w as u16 as i16) as i32, ((w >> 16) as u16 as i16) as i32)
}

impl SrtElem {
    fn words(&self) -> [u32; 2] {
        let (cst, ex) = match &self.value {
            SrtValue::Const(v) => (ELEM_CONST, *v),
            SrtValue::Fx16 { offset, .. }
            | SrtValue::Fx32 { offset, .. }
            | SrtValue::Rot { offset, .. } => (0, *offset),
        };
        let fx16 = if self.fx16 { ELEM_FX16 } else { 0 };
        [
            self.step.bits() << 30 | cst | fx16 | self.last_interp as u32,
            ex,
        ]
    }

    /// Sample a scale/translation element at `frame` (fx32 domain).
    pub fn sample_value(&self, frame: u32) -> i32 {
        let li = self.last_interp as u32;
        match &self.value {
            SrtValue::Const(v) => *v as i32,
            SrtValue::Fx16 { data, .. } => {
                let v: Vec<i32> = data.iter().map(|&x| x as i32).collect();
                sample_i32(&v, self.step, li, frame)
            }
            SrtValue::Fx32 { data, .. } => sample_i32(data, self.step, li, frame),
            SrtValue::Rot { data, .. } => sin_cos(data.first().copied().unwrap_or(0)).0,
        }
    }

    /// Sample a rotation element at `frame`: `(sin, cos)` in fx16 units, each linearly
    /// interpolated between stored frames.
    pub fn sample_rot(&self, frame: u32) -> (i32, i32) {
        let li = self.last_interp as u32;
        match &self.value {
            SrtValue::Const(v) => sin_cos(*v),
            SrtValue::Rot { data, .. } => {
                let s: Vec<i32> = data.iter().map(|&w| sin_cos(w).0).collect();
                let c: Vec<i32> = data.iter().map(|&w| sin_cos(w).1).collect();
                (
                    sample_i32(&s, self.step, li, frame),
                    sample_i32(&c, self.step, li, frame),
                )
            }
            _ => (0, 4096),
        }
    }
}

/// One texture SRT animation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TexSrtAnm {
    pub header: AnmHeader,
    pub num_frame: u16,
    /// `NNSG3dTexSRTAnmOption`.
    pub flag: u8,
    /// `NNSG3dTexMtxMode` (0 Maya, 1 SOFTIMAGE|3D, 2 3ds max, 3 XSI). Kept as stored:
    /// some corpus files hold values outside 0–3 here (see [`Self::tex_mtx_mode_documented`]).
    pub tex_mtx_mode: u8,
    /// Entry data is regenerated from `elems` on write.
    pub dict: ResDict<TexSrtEntry>,
    pub elems: Vec<[SrtElem; 5]>,
}

/// A `.nsbta` file.
pub type Nsbta = AnimFile<TexSrtAnm>;

impl TexSrtAnm {
    /// True when `texMtxMode` is one of the four documented values.
    pub fn tex_mtx_mode_documented(&self) -> bool {
        self.tex_mtx_mode <= 3
    }

    /// JSON with every frame sampled; scale and translation as reals, rotation as
    /// degrees (from the interpolated sin/cos) plus the raw pair.
    pub fn to_json(&self) -> Value {
        let mats: Vec<Value> = self
            .dict
            .entries
            .iter()
            .zip(&self.elems)
            .map(|((name, _), elems)| {
                let mut m = serde_json::Map::new();
                m.insert("material".into(), json!(name.as_str_lossy()));
                for (i, e) in elems.iter().enumerate() {
                    let frames: Vec<Value> = (0..self.num_frame as u32)
                        .map(|f| {
                            if i == ROT {
                                let (s, c) = e.sample_rot(f);
                                json!({
                                    "deg": (s as f64).atan2(c as f64).to_degrees(),
                                    "sin": fx(s),
                                    "cos": fx(c),
                                })
                            } else {
                                json!(fx(e.sample_value(f)))
                            }
                        })
                        .collect();
                    m.insert(
                        ELEMENTS[i].into(),
                        json!({
                            "const": matches!(e.value, SrtValue::Const(_)),
                            "frame_step": e.step.step(),
                            "frames": frames,
                        }),
                    );
                }
                Value::Object(m)
            })
            .collect();
        json!({
            "num_frame": self.num_frame,
            "revision": self.header.revision,
            "tex_mtx_mode": self.tex_mtx_mode,
            "interpolation": self.flag & OPTION_INTERPOLATION != 0,
            "interp_end_to_start": self.flag & OPTION_END_TO_START_INTERPOLATION != 0,
            "materials": mats,
        })
    }
}

impl Anim for TexSrtAnm {
    const FILE_SIG: [u8; 4] = *b"BTA0";
    const BLOCK_KIND: [u8; 4] = *b"SRT0";
    const CATEGORY0: u8 = b'M';
    const CATEGORY1: [u8; 2] = *b"TA";
}

impl Codec for TexSrtAnm {
    fn parse(b: &Bytes, at: usize, claims: &mut Claims) -> Result<Self> {
        let header = AnmHeader::parse(b, at, Self::CATEGORY0, &Self::CATEGORY1)?;
        let num_frame = b.u16(at + 4)?;
        let flag = b.u8(at + 6)?;
        let tex_mtx_mode = b.u8(at + 7)?;
        if flag & !0x3 != 0 {
            return Err(Error::InvalidField {
                what: "TexSRTAnm flag",
                value: flag as u64,
            });
        }
        claims.claim(at, 8);
        let dict = ResDict::<TexSrtEntry>::parse(b, at + 8, claims)?;
        let mut elems = Vec::with_capacity(dict.entries.len());
        for (_, e) in &dict.entries {
            let mut out = Vec::with_capacity(5);
            for (i, &[w, ex]) in e.0.iter().enumerate() {
                if w & 0x0FFF_0000 != 0 {
                    return Err(Error::InvalidField {
                        what: "TexSRTElem reserved bits",
                        value: w as u64,
                    });
                }
                let step = FrameStep::from_bits(w >> 30)?;
                let fx16 = w & ELEM_FX16 != 0;
                let last_interp = w as u16;
                let value = if w & ELEM_CONST != 0 {
                    SrtValue::Const(ex)
                } else {
                    if i == ROT && fx16 {
                        return Err(Error::Malformed("FX16 rotation element".into()));
                    }
                    let n = data_count(step, last_interp as u32, num_frame)?;
                    let o = crate::layout::end_of(at, ex as usize)?;
                    let size = if fx16 { 2 } else { 4 };
                    let len = array_len(n, size, b.data.len(), "texture SRT data")?;
                    let raw = b.slice(o, len)?;
                    claims.claim(o, len);
                    if i == ROT {
                        SrtValue::Rot {
                            offset: ex,
                            data: raw
                                .chunks_exact(4)
                                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                                .collect(),
                        }
                    } else if fx16 {
                        SrtValue::Fx16 {
                            offset: ex,
                            data: raw
                                .chunks_exact(2)
                                .map(|c| i16::from_le_bytes([c[0], c[1]]))
                                .collect(),
                        }
                    } else {
                        SrtValue::Fx32 {
                            offset: ex,
                            data: raw
                                .chunks_exact(4)
                                .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                                .collect(),
                        }
                    }
                };
                out.push(SrtElem {
                    step,
                    fx16,
                    last_interp,
                    value,
                });
            }
            elems.push(out.try_into().unwrap());
        }
        Ok(Self {
            header,
            num_frame,
            flag,
            tex_mtx_mode,
            dict,
            elems,
        })
    }

    fn write(&self, c: &mut Canvas, at: usize) -> Result<()> {
        if self.elems.len() != self.dict.entries.len() {
            return Err(Error::Malformed(
                "element count disagrees with dictionary".into(),
            ));
        }
        self.header.write(c, at)?;
        c.u16(at + 4, self.num_frame)?;
        c.u8(at + 6, self.flag)?;
        c.u8(at + 7, self.tex_mtx_mode)?;
        let mut dict = self.dict.clone();
        for ((_, e), elems) in dict.entries.iter_mut().zip(&self.elems) {
            for (i, el) in elems.iter().enumerate() {
                e.0[i] = el.words();
                match &el.value {
                    SrtValue::Const(_) => {}
                    SrtValue::Fx16 { offset, data } => {
                        for (k, v) in data.iter().enumerate() {
                            c.u16(at + *offset as usize + 2 * k, *v as u16)?;
                        }
                    }
                    SrtValue::Fx32 { offset, data } => {
                        for (k, v) in data.iter().enumerate() {
                            c.u32(at + *offset as usize + 4 * k, *v as u32)?;
                        }
                    }
                    SrtValue::Rot { offset, data } => {
                        for (k, v) in data.iter().enumerate() {
                            c.u32(at + *offset as usize + 4 * k, *v)?;
                        }
                    }
                }
            }
        }
        dict.write(c, at + 8)
    }
}
