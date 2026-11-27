//! nSpace engine model files (`BDL0`, stored as `.nsbmd`).
//!
//! The engine loads these next to NITRO-System `BMD0` files and reads them with its own
//! code: its model-set getter returns `file + word[0x10]` and its texture-set getter
//! `file + word[0x14]` when that word is nonzero (the `BMD0` getters go through the
//! block offset table instead). The layout, from those readers and the files:
//!
//! | offset | field |
//! |--------|-------|
//! | 0x00 | `BDL0`, byte-order mark 0xFEFF, `u16` version (1 or 2), `u32` file size, `u16` header size 16, `u16` block count (1 in version 1, 3 in version 2) |
//! | 0x10 | `u32` model set offset (0x1C) |
//! | 0x14 | `u32` `TEX0` offset, or 0 |
//! | 0x18 | `u32` offset of the `TEX0` texel data (`TEX0` offset + its texData offset), or 0 |
//! | 0x1C | model set: `u16` model count, `u16` 0, `u32` offset of each model (from the set) |
//! | ... | the models, back to back, to the `TEX0` block or the end of the file |
//! | ... | a NITRO-System `TEX0` block (`NNSG3dResTex`) to the end of the file |
//!
//! Each model starts with a `u32` name hash; bytes 5, 6 and 7 count its materials
//! (0x30-byte records at the offset stored at +0x30), texture bindings (+0x34) and
//! palette bindings (+0x38). A binding record is the texture or palette name — 16
//! bytes in version 2, a `u32` hash in version 1 — then `u16` material count and `u16`
//! offset (from the record) of that many `u8` material indices. Version 1 `TEX0`
//! dictionaries hold the same `u32` hashes, zero-padded, in their 16-byte name slots, so
//! bindings match texture names in both versions. The rest of a model is kept as bytes.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(all(test, not(feature = "std")))]
extern crate std;

/// `alloc` names the `std` prelude would otherwise provide.
#[allow(unused_imports)]
mod prelude {
    pub(crate) use alloc::borrow::ToOwned;
    pub(crate) use alloc::boxed::Box;
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
}
#[allow(unused_imports)]
use prelude::*;

pub mod catalog;

use core::fmt;

use formatkit_core::Endian;
use formatkit_layout::{
    pack_counted_offset_array, parse_counted_offset_array_with_count, CountedOffsetArraySpec,
    IntWidth, OffsetBase, PackPolicy,
};
use nds_g3d::TexSet;

pub const SIGNATURE: [u8; 4] = *b"BDL0";
const HEADER: usize = 0x1c;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::error::Error for Error {}

pub type Result<T> = core::result::Result<T, Error>;

fn bad<T>(m: impl Into<String>) -> Result<T> {
    Err(Error(m.into()))
}

fn u16_at(d: &[u8], o: usize) -> Result<u16> {
    d.get(o..o + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| Error(format!("u16 at 0x{o:x} past the end")))
}

fn u32_at(d: &[u8], o: usize) -> Result<u32> {
    d.get(o..o + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| Error(format!("u32 at 0x{o:x} past the end")))
}

/// A texture or palette binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// The name (version 2) or its `u32` hash (version 1), as stored.
    pub key: Vec<u8>,
    pub materials: Vec<u8>,
}

impl Binding {
    /// The name as a `TEX0` dictionary key: the stored name (version 2), or the hash in
    /// the first four bytes and zeros after (version 1, whose `TEX0` dictionaries store
    /// the same hashes in their name slots).
    pub fn name(&self) -> Option<nds_g3d::ResName> {
        let mut n = [0u8; 16];
        if self.key.len() > 16 {
            return None;
        }
        n[..self.key.len()].copy_from_slice(&self.key);
        Some(nds_g3d::ResName(n))
    }
}

/// A dictionary name for display: the text when it is printable, else the `u32` hash in
/// its first four bytes as hex.
pub fn name_text(n: &nds_g3d::ResName) -> String {
    let b = &n.0;
    let len = b.iter().position(|&c| c == 0).unwrap_or(16);
    if len > 0
        && b[..len].iter().all(|c| c.is_ascii_graphic() || *c == b' ')
        && b[len..].iter().all(|&c| c == 0)
    {
        n.as_str_lossy()
    } else {
        format!("{:08x}", u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

/// One model: its bytes as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub data: Vec<u8>,
}

impl Model {
    pub fn name_hash(&self) -> u32 {
        u32_at(&self.data, 0).unwrap_or(0)
    }
    pub fn material_count(&self) -> u8 {
        self.data.get(5).copied().unwrap_or(0)
    }

    fn bindings(&self, count_at: usize, table_at: usize, key_len: usize) -> Result<Vec<Binding>> {
        let d = &self.data;
        let n = *d.get(count_at).ok_or(Error("model too short".into()))? as usize;
        let base = u32_at(d, table_at)? as usize;
        let stride = key_len + 4;
        (0..n)
            .map(|i| {
                let r = base + i * stride;
                let key = d
                    .get(r..r + key_len)
                    .ok_or_else(|| Error(format!("binding {i} past the model")))?
                    .to_vec();
                let num = u16_at(d, r + key_len)? as usize;
                let off = u16_at(d, r + key_len + 2)? as usize;
                let materials = d
                    .get(r + off..r + off + num)
                    .ok_or_else(|| Error(format!("binding {i} material list past the model")))?
                    .to_vec();
                Ok(Binding { key, materials })
            })
            .collect()
    }

    /// Texture bindings (`key_len` 16 for version 2, 4 for version 1).
    pub fn texture_bindings(&self, version: u16) -> Result<Vec<Binding>> {
        self.bindings(6, 0x34, key_len(version))
    }

    pub fn palette_bindings(&self, version: u16) -> Result<Vec<Binding>> {
        self.bindings(7, 0x38, key_len(version))
    }

    /// `(texture, palette)` name pairs that share a material.
    pub fn texture_pairs(
        &self,
        version: u16,
    ) -> Result<Vec<(nds_g3d::ResName, Option<nds_g3d::ResName>)>> {
        let tex = self.texture_bindings(version)?;
        let pal = self.palette_bindings(version)?;
        let mut out = Vec::new();
        for t in &tex {
            let Some(tn) = t.name() else { continue };
            let pn = pal
                .iter()
                .find(|p| p.materials.iter().any(|m| t.materials.contains(m)))
                .and_then(Binding::name);
            if !out.contains(&(tn, pn)) {
                out.push((tn, pn));
            }
        }
        Ok(out)
    }
}

fn key_len(version: u16) -> usize {
    if version >= 2 {
        16
    } else {
        4
    }
}

/// The `TEX0` block: parsed when the NITRO-System reader takes it and writes it back
/// exactly, otherwise kept as bytes.
#[derive(Debug, Clone, PartialEq)]
pub enum Textures {
    Parsed(Box<TexSet>),
    Raw { data: Vec<u8>, reason: String },
}

impl Textures {
    fn parse(d: &[u8]) -> Self {
        match TexSet::parse(d) {
            Ok(t) => {
                let mut w = Vec::new();
                t.write(&mut w);
                if w == d {
                    Self::Parsed(Box::new(t))
                } else {
                    Self::Raw {
                        data: d.to_vec(),
                        reason: "TEX0 does not write back exactly".into(),
                    }
                }
            }
            Err(e) => Self::Raw {
                data: d.to_vec(),
                reason: format!("TEX0: {e}"),
            },
        }
    }
    fn bytes(&self) -> Vec<u8> {
        match self {
            Self::Parsed(t) => {
                let mut w = Vec::new();
                t.write(&mut w);
                w
            }
            Self::Raw { data, .. } => data.clone(),
        }
    }
    pub fn set(&self) -> Option<&TexSet> {
        match self {
            Self::Parsed(t) => Some(t),
            Self::Raw { .. } => None,
        }
    }
}

/// A parsed `BDL0` file.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelFile {
    pub version: u16,
    /// The header's block count as stored.
    pub block_count: u16,
    /// The `u16` after the model count.
    pub set_pad: u16,
    pub models: Vec<Model>,
    pub textures: Option<Textures>,
}

impl ModelFile {
    pub fn parse(d: &[u8]) -> Result<Self> {
        if d.len() < HEADER + 4 || d[..4] != SIGNATURE {
            return bad("not a BDL0 file");
        }
        if u16_at(d, 4)? != 0xfeff {
            return bad("byte-order mark");
        }
        let version = u16_at(d, 6)?;
        if u32_at(d, 8)? as usize != d.len() {
            return bad("file size");
        }
        if u16_at(d, 0xc)? != 16 {
            return bad("header size");
        }
        let block_count = u16_at(d, 0xe)?;
        let (set, tex, texel) = (
            u32_at(d, 0x10)? as usize,
            u32_at(d, 0x14)? as usize,
            u32_at(d, 0x18)? as usize,
        );
        if set != HEADER {
            return bad(format!("model set offset 0x{set:x}"));
        }
        let set_end = if tex == 0 { d.len() } else { tex };
        if set_end <= set + 4 || set_end > d.len() {
            return bad(format!("TEX0 offset 0x{tex:x}"));
        }
        let textures = if tex == 0 {
            if texel != 0 {
                return bad("texel data offset without TEX0");
            }
            None
        } else {
            let block = &d[tex..];
            if block.get(..4) != Some(b"TEX0") || u32_at(block, 4)? as usize != block.len() {
                return bad("TEX0 block does not run to the end of the file");
            }
            if texel != tex + u32_at(block, 0x14)? as usize {
                return bad("texel data offset");
            }
            Some(Textures::parse(block))
        };
        let s = &d[set..set_end];
        let n = u16_at(s, 0)? as usize;
        let set_pad = u16_at(s, 2)?;
        if n == 0 {
            return bad("empty model set");
        }
        const MODEL_SET_SPEC: CountedOffsetArraySpec = CountedOffsetArraySpec {
            array_offset: 4,
            count: 0,
            count_adjust: 0,
            entry_width: IntWidth::U32,
            endian: Endian::Little,
            offset_base: OffsetBase::Absolute,
            offset_unit: 1,
            trailing_zero_trim: false,
            has_eof_sentinel: false,
            bit_shift: 0,
            bit_mask: u64::MAX,
            skip_zero_entries: false,
            skip_sentinel: None,
            order_policy: formatkit_layout::OffsetOrderPolicy::RequireMonotonic,
            zero_count_implicit_blob: false,
            max_entries: u16::MAX as usize,
        };
        let spans = parse_counted_offset_array_with_count(s, &MODEL_SET_SPEC, n)
            .map_err(|e| Error(format!("model set: {e}")))?;
        if spans[0].offset as usize != 4 + 4 * n {
            return bad("first model offset");
        }
        let mut models = Vec::with_capacity(n);
        for span in spans {
            if span.size == 0 {
                return bad(format!("model {} offsets out of order", span.index));
            }
            models.push(Model {
                data: span.slice(s).unwrap_or(&[]).to_vec(),
            });
        }
        Ok(Self {
            version,
            block_count,
            set_pad,
            models,
            textures,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut set_header = [0u8; 4];
        set_header[..2].copy_from_slice(&(self.models.len() as u16).to_le_bytes());
        set_header[2..4].copy_from_slice(&self.set_pad.to_le_bytes());
        let set_spec = CountedOffsetArraySpec {
            array_offset: 4,
            count: self.models.len(),
            count_adjust: 0,
            entry_width: IntWidth::U32,
            endian: Endian::Little,
            offset_base: OffsetBase::Absolute,
            offset_unit: 1,
            trailing_zero_trim: false,
            has_eof_sentinel: false,
            bit_shift: 0,
            bit_mask: u64::MAX,
            skip_zero_entries: false,
            skip_sentinel: None,
            order_policy: formatkit_layout::OffsetOrderPolicy::RequireMonotonic,
            zero_count_implicit_blob: false,
            max_entries: u16::MAX as usize,
        };
        let payloads: Vec<&[u8]> = self.models.iter().map(|m| m.data.as_slice()).collect();
        let set = pack_counted_offset_array(&set_spec, &PackPolicy::TIGHT, &set_header, &payloads)
            .expect("BDL0 model set fits in u32");
        let tex = self.textures.as_ref().map(Textures::bytes);
        let size = HEADER + set.len() + tex.as_ref().map_or(0, Vec::len);
        let mut out = Vec::with_capacity(size);
        out.extend_from_slice(&SIGNATURE);
        out.extend_from_slice(&0xfeffu16.to_le_bytes());
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&(size as u32).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(&self.block_count.to_le_bytes());
        out.extend_from_slice(&(HEADER as u32).to_le_bytes());
        let (t, x) = match &tex {
            Some(b) => {
                let t = HEADER + set.len();
                (t, t + u32_at(b, 0x14).unwrap_or(0) as usize)
            }
            None => (0, 0),
        };
        out.extend_from_slice(&(t as u32).to_le_bytes());
        out.extend_from_slice(&(x as u32).to_le_bytes());
        out.extend_from_slice(&set);
        if let Some(b) = tex {
            out.extend_from_slice(&b);
        }
        out
    }

    /// `(texture index, palette index, bound)` pairs to export: those bound through a
    /// shared material, then every other texture with a guessed palette.
    pub fn texture_pairs(&self) -> Vec<(usize, Option<usize>, bool)> {
        let Some(t) = self.textures.as_ref().and_then(Textures::set) else {
            return Vec::new();
        };
        let binds: Vec<_> = self
            .models
            .iter()
            .filter_map(|m| m.texture_pairs(self.version).ok())
            .flatten()
            .map(|(a, b)| (Some(a), b))
            .collect();
        t.pairs(&binds)
    }

    /// A JSON summary.
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::json;
        let v = self.version;
        json!({
            "signature": "BDL0",
            "version": v,
            "block_count": self.block_count,
            "models": self.models.iter().map(|m| {
                let names = |b: Result<Vec<Binding>>| -> serde_json::Value {
                    match b {
                        Ok(b) => json!(b.iter().map(|x| x.name().map(|n| name_text(&n))).collect::<Vec<_>>()),
                        Err(e) => json!({"error": e.0}),
                    }
                };
                json!({
                    "name_hash": format!("{:08x}", m.name_hash()),
                    "bytes": m.data.len(),
                    "materials": m.material_count(),
                    "textures": names(m.texture_bindings(v)),
                    "palettes": names(m.palette_bindings(v)),
                })
            }).collect::<Vec<_>>(),
            "textures": match &self.textures {
                None => serde_json::Value::Null,
                Some(Textures::Parsed(t)) => json!({
                    "textures": t.dict_tex.entries.iter().map(|e| name_text(&e.name)).collect::<Vec<_>>(),
                    "palettes": t.dict_pltt.entries.iter().map(|e| name_text(&e.name)).collect::<Vec<_>>(),
                }),
                Some(Textures::Raw { data, reason }) => json!({"bytes": data.len(), "unparsed": reason}),
            },
        })
    }
}
