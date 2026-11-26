//! `.nsbma` material color animation (`BMA0` / block `MAT0`).
//!
//! Source: `G3D_BinaryFormat.pdf` §3.5 (MatColAnm pseudo-struct, tables 3-39..3-42) and
//! `res_struct.h` `NNSG3dResMatCAnm`, `NNSG3dResDictMatCAnmData`, `NNSG3dMatCElem`:
//!
//! ```text
//! NNSG3dResAnmHeader anmHeader;  // 'M', 'MA'
//! u16 numFrame; u16 flag;        // NNSG3dMatCAnmOption
//! NNSG3dResDict dict;            // material -> u32 diffuse, ambient, specular,
//!                                //   emission, polygon_alpha  (NNSG3dMatCElem)
//! u16 rgbData[]; PADDING(4); u8 alphaData[]; PADDING(4);
//! ```
//! `NNSG3dMatCElem`: bits 31–30 frame step, bit 29 CONST, bits 28–16 LAST_INTERP,
//! bits 15–0 the constant (GXRgb or 5-bit alpha) or the offset of the data from the
//! MatColAnm start. Colors are GXRgb (`R 4..0, G 9..5, B 14..10`); alpha is 0–31.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};
use serde_json::{json, Value};

use crate::anmset::{Anim, AnimFile, AnmHeader, Codec};
use crate::dict::{DictData, ResDict};
use crate::frame::{data_count, sample_i32, FrameStep};
use crate::layout::{array_len, Bytes, Canvas, Claims};

/// `NNS_G3D_MATCANM_OPTION_INTERPOLATION`.
pub const OPTION_INTERPOLATION: u16 = 0x0001;
/// `NNS_G3D_MATCANM_OPTION_END_TO_START_INTERPOLATION`.
pub const OPTION_END_TO_START_INTERPOLATION: u16 = 0x0002;

/// The five animated material values, in dictionary-data order.
pub const ELEMENTS: [&str; 5] = [
    "diffuse",
    "ambient",
    "specular",
    "emission",
    "polygon_alpha",
];

/// The raw `NNSG3dMatCElem` words of one material (dictionary data, 20 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatCEntry(pub [u32; 5]);

impl DictData for MatCEntry {
    const SIZE: usize = 20;
    fn decode(b: &[u8]) -> Result<Self> {
        let mut w = [0u32; 5];
        for (i, v) in w.iter_mut().enumerate() {
            *v = u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap());
        }
        Ok(Self(w))
    }
    fn encode(&self, out: &mut [u8]) {
        for (i, v) in self.0.iter().enumerate() {
            out[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
}

/// The value of one element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatCValue {
    /// CONST: the low 16 bits.
    Const(u16),
    /// A GXRgb per stored frame.
    Rgb { offset: u16, data: Vec<u16> },
    /// A 5-bit alpha per stored frame.
    Alpha { offset: u16, data: Vec<u8> },
}

/// One decoded `NNSG3dMatCElem`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatCElem {
    pub step: FrameStep,
    /// `LAST_INTERP` (13 bits).
    pub last_interp: u16,
    pub value: MatCValue,
}

impl MatCElem {
    fn word(&self) -> u32 {
        let (cst, low) = match &self.value {
            MatCValue::Const(v) => (1, *v),
            MatCValue::Rgb { offset, .. } | MatCValue::Alpha { offset, .. } => (0, *offset),
        };
        self.step.bits() << 30 | cst << 29 | (self.last_interp as u32 & 0x1FFF) << 16 | low as u32
    }

    /// Sample at integer `frame`: `[r, g, b]` (0–31) for colors, `[a]` for alpha.
    pub fn sample(&self, frame: u32, alpha: bool) -> Vec<i32> {
        let li = self.last_interp as u32;
        match &self.value {
            MatCValue::Const(v) if alpha => vec![(*v & 0x1F) as i32],
            MatCValue::Const(v) => rgb(*v).to_vec(),
            MatCValue::Alpha { data, .. } => {
                let v: Vec<i32> = data.iter().map(|&a| a as i32).collect();
                vec![sample_i32(&v, self.step, li, frame)]
            }
            MatCValue::Rgb { data, .. } => (0..3)
                .map(|c| {
                    let v: Vec<i32> = data.iter().map(|&x| rgb(x)[c]).collect();
                    sample_i32(&v, self.step, li, frame)
                })
                .collect(),
        }
    }
}

/// GXRgb to `[r, g, b]`.
pub fn rgb(v: u16) -> [i32; 3] {
    [
        (v & 0x1F) as i32,
        (v >> 5 & 0x1F) as i32,
        (v >> 10 & 0x1F) as i32,
    ]
}

/// One material color animation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatCAnm {
    pub header: AnmHeader,
    pub num_frame: u16,
    /// `NNSG3dMatCAnmOption`.
    pub flag: u16,
    /// Entry data is regenerated from `elems` on write.
    pub dict: ResDict<MatCEntry>,
    /// Decoded elements per material.
    pub elems: Vec<[MatCElem; 5]>,
}

/// A `.nsbma` file.
pub type Nsbma = AnimFile<MatCAnm>;

impl MatCAnm {
    /// JSON with every frame sampled.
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
                    let alpha = i == 4;
                    let frames: Vec<Value> = (0..self.num_frame as u32)
                        .map(|f| {
                            let s = e.sample(f, alpha);
                            if alpha {
                                json!(s[0])
                            } else {
                                json!(s)
                            }
                        })
                        .collect();
                    m.insert(
                        ELEMENTS[i].into(),
                        json!({
                            "const": matches!(e.value, MatCValue::Const(_)),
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
            "interpolation": self.flag & OPTION_INTERPOLATION != 0,
            "interp_end_to_start": self.flag & OPTION_END_TO_START_INTERPOLATION != 0,
            "materials": mats,
        })
    }
}

impl Anim for MatCAnm {
    const FILE_SIG: [u8; 4] = *b"BMA0";
    const BLOCK_KIND: [u8; 4] = *b"MAT0";
    const CATEGORY0: u8 = b'M';
    const CATEGORY1: [u8; 2] = *b"MA";
}

impl Codec for MatCAnm {
    fn parse(b: &Bytes, at: usize, claims: &mut Claims) -> Result<Self> {
        let header = AnmHeader::parse(b, at, Self::CATEGORY0, &Self::CATEGORY1)?;
        let num_frame = b.u16(at + 4)?;
        let flag = b.u16(at + 6)?;
        if flag & !0x3 != 0 {
            return Err(Error::InvalidField {
                what: "MatColAnm flag",
                value: flag as u64,
            });
        }
        claims.claim(at, 8);
        let dict = ResDict::<MatCEntry>::parse(b, at + 8, claims)?;
        let mut elems = Vec::with_capacity(dict.entries.len());
        for (_, e) in &dict.entries {
            let mut out = Vec::with_capacity(5);
            for (i, &w) in e.0.iter().enumerate() {
                let step = FrameStep::from_bits(w >> 30)?;
                let last_interp = (w >> 16 & 0x1FFF) as u16;
                let low = (w & 0xFFFF) as u16;
                let value = if w & 0x2000_0000 != 0 {
                    MatCValue::Const(low)
                } else {
                    let n = data_count(step, last_interp as u32, num_frame)?;
                    let o = at + low as usize;
                    if i == 4 {
                        let len = array_len(n, 1, b.data.len(), "alpha data")?;
                        claims.claim(o, len);
                        MatCValue::Alpha {
                            offset: low,
                            data: b.slice(o, len)?.to_vec(),
                        }
                    } else {
                        let len = array_len(n, 2, b.data.len(), "color data")?;
                        let raw = b.slice(o, len)?;
                        claims.claim(o, len);
                        MatCValue::Rgb {
                            offset: low,
                            data: raw
                                .chunks_exact(2)
                                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                                .collect(),
                        }
                    }
                };
                out.push(MatCElem {
                    step,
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
        c.u16(at + 6, self.flag)?;
        let mut dict = self.dict.clone();
        for ((_, e), elems) in dict.entries.iter_mut().zip(&self.elems) {
            for (i, el) in elems.iter().enumerate() {
                e.0[i] = el.word();
                match &el.value {
                    MatCValue::Const(_) => {}
                    MatCValue::Rgb { offset, data } => {
                        for (k, v) in data.iter().enumerate() {
                            c.u16(at + *offset as usize + 2 * k, *v)?;
                        }
                    }
                    MatCValue::Alpha { offset, data } => {
                        c.put(at + *offset as usize, data)?;
                    }
                }
            }
        }
        dict.write(c, at + 8)
    }
}
