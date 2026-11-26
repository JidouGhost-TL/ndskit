//! `.nsbtp` texture pattern animation (`BTP0` / block `PAT0`).
//!
//! Source: `G3D_BinaryFormat.pdf` §3.4 (TexPatAnm pseudo-struct, tables 3-36/3-37) and
//! `res_struct.h` `NNSG3dResTexPatAnm`, `NNSG3dResDictTexPatAnmData`,
//! `NNSG3dResTexPatAnmFV`:
//!
//! ```text
//! NNSG3dResAnmHeader anmHeader;  // 'M', 'TP'
//! u16 numFrame; u8 numTex; u8 numPltt; u16 ofsTexName; u16 ofsPlttName;
//! NNSG3dResDict dict;            // material name -> { u16 numFV; u16 flag;
//!                                //   fx16 ratioDataFrame; u16 offset }
//! NNSG3dResTexPatAnmFV fv[];     // { u16 idxFrame; u8 idTex; u8 idPltt }
//! NNSG3dResName texName[numTex]; NNSG3dResName plttName[numPltt];
//! ```
//! FV data is FV-key format (intermediate format §5.1.3): from `idxFrame` on, the
//! material shows texture `idTex` and palette `idPltt`; frames are not interpolated.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};
use serde_json::{json, Value};

use crate::anmset::{Anim, AnimFile, AnmHeader, Codec};
use crate::dict::{DictData, ResDict, ResName};
use crate::layout::{array_len, Bytes, Canvas, Claims};

/// `idPltt` value meaning "no palette for this key" (seen on the corpus with
/// palette-less materials).
pub const NO_PLTT: u8 = 0xFF;

/// Dictionary data per material (`NNSG3dResDictTexPatAnmData`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexPatEntry {
    pub num_fv: u16,
    /// `NNSG3dTexPatAnmOption` (`NOPLTT = 1`; documented as unused).
    pub flag: u16,
    /// `numFV / numFrame` as fx16, a search hint.
    pub ratio_data_frame: i16,
    /// Offset of the FV keys from the TexPatAnm start.
    pub offset: u16,
}

impl DictData for TexPatEntry {
    const SIZE: usize = 8;
    fn decode(b: &[u8]) -> Result<Self> {
        let u = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        Ok(Self {
            num_fv: u(0),
            flag: u(2),
            ratio_data_frame: u(4) as i16,
            offset: u(6),
        })
    }
    fn encode(&self, out: &mut [u8]) {
        out[0..2].copy_from_slice(&self.num_fv.to_le_bytes());
        out[2..4].copy_from_slice(&self.flag.to_le_bytes());
        out[4..6].copy_from_slice(&self.ratio_data_frame.to_le_bytes());
        out[6..8].copy_from_slice(&self.offset.to_le_bytes());
    }
}

/// One FV key (`NNSG3dResTexPatAnmFV`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexPatKey {
    pub idx_frame: u16,
    pub id_tex: u8,
    pub id_pltt: u8,
}

/// One texture pattern animation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TexPatAnm {
    pub header: AnmHeader,
    pub num_frame: u16,
    pub ofs_tex_name: u16,
    pub ofs_pltt_name: u16,
    pub dict: ResDict<TexPatEntry>,
    /// FV keys of each dictionary entry, in entry order.
    pub keys: Vec<Vec<TexPatKey>>,
    pub tex_names: Vec<ResName>,
    pub pltt_names: Vec<ResName>,
}

/// A `.nsbtp` file.
pub type Nsbtp = AnimFile<TexPatAnm>;

impl TexPatAnm {
    /// The key in effect at `frame` for material entry `mat` (the last key whose
    /// `idxFrame <= frame`, or the first key).
    pub fn key_at(&self, mat: usize, frame: u16) -> Option<TexPatKey> {
        let keys = self.keys.get(mat)?;
        let i = keys.partition_point(|k| k.idx_frame <= frame);
        keys.get(i.saturating_sub(1)).copied()
    }

    /// JSON: names, keys and the texture/palette shown on every frame.
    pub fn to_json(&self) -> Value {
        let tex: Vec<String> = self.tex_names.iter().map(|n| n.as_str_lossy()).collect();
        let pltt: Vec<String> = self.pltt_names.iter().map(|n| n.as_str_lossy()).collect();
        let name_of = |list: &[String], id: u8| -> Value {
            list.get(id as usize).map_or(Value::Null, |s| json!(s))
        };
        let materials: Vec<Value> = self
            .dict
            .entries
            .iter()
            .enumerate()
            .map(|(m, (name, e))| {
                let keys: Vec<Value> = self.keys[m]
                    .iter()
                    .map(|k| json!({"frame": k.idx_frame, "tex": k.id_tex, "pltt": k.id_pltt}))
                    .collect();
                let frames: Vec<Value> = (0..self.num_frame)
                    .map(|f| match self.key_at(m, f) {
                        Some(k) => json!({
                            "tex": name_of(&tex, k.id_tex),
                            "pltt": name_of(&pltt, k.id_pltt),
                        }),
                        None => Value::Null,
                    })
                    .collect();
                json!({
                    "material": name.as_str_lossy(),
                    "flag": e.flag,
                    "keys": keys,
                    "frames": frames,
                })
            })
            .collect();
        json!({
            "num_frame": self.num_frame,
            "revision": self.header.revision,
            "textures": tex,
            "palettes": pltt,
            "materials": materials,
        })
    }
}

fn names(b: &Bytes, at: usize, n: usize, claims: &mut Claims) -> Result<Vec<ResName>> {
    let raw = b.slice(at, n * 16)?;
    claims.claim(at, n * 16);
    raw.chunks_exact(16).map(crate::dict::parse_name).collect()
}

impl Anim for TexPatAnm {
    const FILE_SIG: [u8; 4] = *b"BTP0";
    const BLOCK_KIND: [u8; 4] = *b"PAT0";
    const CATEGORY0: u8 = b'M';
    const CATEGORY1: [u8; 2] = *b"TP";
}

impl Codec for TexPatAnm {
    fn parse(b: &Bytes, at: usize, claims: &mut Claims) -> Result<Self> {
        let header = AnmHeader::parse(b, at, Self::CATEGORY0, &Self::CATEGORY1)?;
        let num_frame = b.u16(at + 4)?;
        let num_tex = b.u8(at + 6)? as usize;
        let num_pltt = b.u8(at + 7)? as usize;
        let ofs_tex_name = b.u16(at + 8)?;
        let ofs_pltt_name = b.u16(at + 10)?;
        claims.claim(at, 12);
        let dict = ResDict::<TexPatEntry>::parse(b, at + 12, claims)?;
        let mut keys = Vec::with_capacity(dict.entries.len());
        for (name, e) in &dict.entries {
            let o = at + e.offset as usize;
            let len = array_len(e.num_fv as usize, 4, b.data.len(), "texture pattern keys")?;
            let raw = b.slice(o, len)?;
            claims.claim(o, len);
            let mut list = Vec::with_capacity(e.num_fv as usize);
            for k in raw.chunks_exact(4) {
                let key = TexPatKey {
                    idx_frame: u16::from_le_bytes([k[0], k[1]]),
                    id_tex: k[2],
                    id_pltt: k[3],
                };
                if key.id_tex as usize >= num_tex
                    || (key.id_pltt != NO_PLTT && key.id_pltt as usize >= num_pltt)
                {
                    return Err(Error::Malformed(format!(
                        "{name:?}: key tex {} / pltt {} beyond {num_tex} textures / {num_pltt} palettes",
                        key.id_tex, key.id_pltt
                    )));
                }
                if list
                    .last()
                    .is_some_and(|p: &TexPatKey| p.idx_frame > key.idx_frame)
                {
                    return Err(Error::Malformed(format!(
                        "{name:?}: keys out of frame order"
                    )));
                }
                list.push(key);
            }
            keys.push(list);
        }
        let tex_names = names(b, at + ofs_tex_name as usize, num_tex, claims)?;
        let pltt_names = names(b, at + ofs_pltt_name as usize, num_pltt, claims)?;
        Ok(Self {
            header,
            num_frame,
            ofs_tex_name,
            ofs_pltt_name,
            dict,
            keys,
            tex_names,
            pltt_names,
        })
    }

    fn write(&self, c: &mut Canvas, at: usize) -> Result<()> {
        if self.tex_names.len() > 255 || self.pltt_names.len() > 255 {
            return Err(Error::Malformed(
                "more than 255 texture/palette names".into(),
            ));
        }
        self.header.write(c, at)?;
        c.u16(at + 4, self.num_frame)?;
        c.u8(at + 6, self.tex_names.len() as u8)?;
        c.u8(at + 7, self.pltt_names.len() as u8)?;
        c.u16(at + 8, self.ofs_tex_name)?;
        c.u16(at + 10, self.ofs_pltt_name)?;
        self.dict.write(c, at + 12)?;
        for ((_, e), keys) in self.dict.entries.iter().zip(&self.keys) {
            if keys.len() != e.num_fv as usize {
                return Err(Error::Malformed("key count disagrees with numFV".into()));
            }
            for (i, k) in keys.iter().enumerate() {
                let o = at + e.offset as usize + 4 * i;
                c.u16(o, k.idx_frame)?;
                c.put(o + 2, &[k.id_tex, k.id_pltt])?;
            }
        }
        for (i, n) in self.tex_names.iter().enumerate() {
            c.put(at + self.ofs_tex_name as usize + 16 * i, &n.0)?;
        }
        for (i, n) in self.pltt_names.iter().enumerate() {
            c.put(at + self.ofs_pltt_name as usize + 16 * i, &n.0)?;
        }
        Ok(())
    }
}
