//! Name-tagged texture objects: a 16-byte NUL-padded class name, then little-endian
//! `u32` fields.
//!
//! | Class name | Model |
//! |---|---|
//! | `TextureObject` | [`TextureObject`]: one GX texture (texels, palette, optional second palette) |
//! | `TexturePack`, `TextureData`, `Texture Data` | [`Container`]: an offset/size table of members |
//!
//! ## Source of the layout
//!
//! No decompiled program reads these files, so the layout is **inferred from the corpus**:
//! every field identity below holds in every corpus file and the parser checks each one.
//! The texture format and size codes are the GX `TEXFMT` / `TEXSIZE` values documented in
//! the NITRO-SDK (`GXTexFmt`, `GXTexSizeS`/`GXTexSizeT`), which is how they are decoded.
//!
//! ```text
//! TextureObject
//! 0x00 name[16]      "TextureObject"
//! 0x10 u32 version   0x10000
//! 0x14 u32 0
//! 0x18 u32           1 when slot 5 (a second palette) is present, else 0
//! 0x1c u32 0
//! 0x20 u32 format    GX TEXFMT (1 A3I5, 2 4-colour, 3 16-colour, 4 256-colour, 5 4x4, 6 A5I3, 7 direct)
//! 0x24 u32 s_size    GX TEXSIZE_S (width = 8 << s_size)
//! 0x28 u32 t_size    GX TEXSIZE_T (height = 8 << t_size)
//! 0x2c u32 0
//! 0x30 8 x (u32 size, u32 offset)   slot 0 texels, 1 palette, 5 second palette, others empty
//! 0x70 slot data, packed in slot order; the file ends at the last slot
//! ```
//!
//! The texel slot holds whole rows (`width * bpp / 8` bytes each), at most the height
//! the size code allows: textures shorter than their power-of-two height store only the
//! rows they use.
//!
//! ```text
//! Container
//! 0x00 name[16]      "TexturePack" | "TextureData" | "Texture Data"
//! 0x10 u32 count
//! 0x14 u32 base      start of member data
//! 0x18 u32 table     table bytes (8 * count rounded up to 16), or 0 in the plain form
//! 0x1c u32 0
//! 0x20 count x (u32 offset from base, u32 size)   members are contiguous
//! zero padding up to base, the members, then an optional zero tail
//! ```
//!
//! The plain form (table 0, base `0x20 + 8 * count`) stores a three-member bitmap: an info
//! block, the texels and a palette.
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

use formatkit_layout::{
    pack_fixed_record_table, parse_fixed_record_table, FixedRecordInput, FixedRecordTableSpec,
    IntFieldSpec, LayoutError, OffsetBase, PackPolicy, SizeMode, TableTermination,
};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TexError {
    BadMagic,
    Truncated {
        what: &'static str,
        need: usize,
        have: usize,
    },
    Invalid(String),
}

impl fmt::Display for TexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TexError::BadMagic => f.write_str("not a texture object"),
            TexError::Truncated { what, need, have } => {
                write!(f, "{what}: need {need} bytes, have {have}")
            }
            TexError::Invalid(s) => f.write_str(s),
        }
    }
}

impl core::error::Error for TexError {}

pub type Result<T> = core::result::Result<T, TexError>;

fn bad(s: impl Into<String>) -> TexError {
    TexError::Invalid(s.into())
}

pub const OBJECT_NAME: &[u8] = b"TextureObject";
pub const CONTAINER_NAMES: [&[u8]; 3] = [b"TexturePack", b"TextureData", b"Texture Data"];

const VERSION: u32 = 0x10000;
const SLOTS: usize = 8;
const OBJECT_HEADER: usize = 0x30 + SLOTS * 8;

fn u32_at(d: &[u8], o: usize, what: &'static str) -> Result<u32> {
    let b = d.get(o..o + 4).ok_or(TexError::Truncated {
        what,
        need: o + 4,
        have: d.len(),
    })?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The class name, checked for NUL padding.
pub fn class_name(d: &[u8]) -> Option<&[u8]> {
    let raw = d.get(..16)?;
    let n = raw.iter().position(|&b| b == 0).unwrap_or(16);
    raw[n..].iter().all(|&b| b == 0).then_some(&raw[..n])
}

fn name16(n: &[u8]) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[..n.len()].copy_from_slice(n);
    b
}

/// True when `d` starts with one of the class names this crate reads.
pub fn probe(d: &[u8]) -> bool {
    class_name(d).is_some_and(|n| n == OBJECT_NAME || CONTAINER_NAMES.contains(&n))
}

/// Bits per texel for a GX TEXFMT code (4x4: the 2-bit texel words).
pub fn bits_per_texel(format: u32) -> Option<usize> {
    Some(match format {
        2 | 5 => 2,
        3 => 4,
        1 | 4 | 6 => 8,
        7 => 16,
        _ => return None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureObject {
    pub format: u32,
    pub s_size: u32,
    pub t_size: u32,
    pub texels: Vec<u8>,
    pub palette: Option<Vec<u8>>,
    pub palette2: Option<Vec<u8>>,
}

impl TextureObject {
    pub fn parse(d: &[u8]) -> Result<Self> {
        if class_name(d) != Some(OBJECT_NAME) {
            return Err(TexError::BadMagic);
        }
        if d.len() < OBJECT_HEADER {
            return Err(TexError::Truncated {
                what: "TextureObject header",
                need: OBJECT_HEADER,
                have: d.len(),
            });
        }
        let f = |o| u32_at(d, o, "header");
        let (version, z14, has2, z1c) = (f(0x10)?, f(0x14)?, f(0x18)?, f(0x1c)?);
        let (format, s_size, t_size, z2c) = (f(0x20)?, f(0x24)?, f(0x28)?, f(0x2c)?);
        if version != VERSION {
            return Err(bad(format!("TextureObject: version 0x{version:x}")));
        }
        if z14 != 0 || z1c != 0 || z2c != 0 {
            return Err(bad("TextureObject: reserved header word is not zero"));
        }
        if has2 > 1 {
            return Err(bad(format!("TextureObject: second-palette flag {has2}")));
        }
        let bpp = bits_per_texel(format)
            .ok_or_else(|| bad(format!("TextureObject: GX format {format}")))?;
        if s_size > 7 || t_size > 7 {
            return Err(bad("TextureObject: size code above 7"));
        }
        const OBJECT_SLOTS_SPEC: FixedRecordTableSpec = FixedRecordTableSpec::new(
            8,
            0x30,
            SLOTS,
            Some(IntFieldSpec::u32_le(4)),
            SizeMode::Stored(IntFieldSpec::u32_le(0)),
            TableTermination::Counted(SLOTS),
        )
        .with_skip_empty_zero(true);
        let rows = parse_fixed_record_table(d, &OBJECT_SLOTS_SPEC).map_err(|err| match err {
            LayoutError::OutOfBounds {
                offset,
                size,
                data_len,
                ..
            } => TexError::Truncated {
                what: "slot data",
                need: (offset + size) as usize,
                have: data_len as usize,
            },
            other => bad(format!("TextureObject: {other}")),
        })?;
        let mut pos = OBJECT_HEADER;
        let mut slot: [Option<Vec<u8>>; SLOTS] = Default::default();
        for row in rows {
            let off = row.offset as usize;
            let size = row.size as usize;
            if off != pos {
                return Err(bad(format!(
                    "TextureObject: slot {} at 0x{off:x}, expected 0x{pos:x}",
                    row.index
                )));
            }
            slot[row.index] = Some(row.payload(d).unwrap_or(&[]).to_vec());
            pos = off + size;
        }
        if pos != d.len() {
            return Err(bad(format!(
                "TextureObject: {} bytes after the last slot",
                d.len() - pos
            )));
        }
        if let Some(i) = [2, 3, 4, 6, 7].into_iter().find(|&i| slot[i].is_some()) {
            return Err(bad(format!("TextureObject: unexpected slot {i}")));
        }
        let [texels, palette, _, _, _, palette2, _, _] = slot;
        let texels = texels.ok_or_else(|| bad("TextureObject: no texel slot"))?;
        if (has2 == 1) != palette2.is_some() {
            return Err(bad(
                "TextureObject: second-palette flag disagrees with slot 5",
            ));
        }
        let row = (8usize << s_size) * bpp / 8;
        if texels.len() % row != 0 || texels.len() / row > (8usize << t_size) {
            return Err(bad(format!(
                "TextureObject: {} texel bytes are not whole rows within the height code",
                texels.len()
            )));
        }
        Ok(Self {
            format,
            s_size,
            t_size,
            texels,
            palette,
            palette2,
        })
    }

    pub fn width(&self) -> usize {
        8 << self.s_size
    }

    /// Height of the power-of-two texture the size code names.
    pub fn height_code(&self) -> usize {
        8 << self.t_size
    }

    /// Rows the texel slot stores.
    pub fn rows(&self) -> usize {
        let row = self.width() * bits_per_texel(self.format).unwrap_or(8) / 8;
        self.texels.len() / row.max(1)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = name16(OBJECT_NAME).to_vec();
        for v in [
            VERSION,
            0,
            u32::from(self.palette2.is_some()),
            0,
            self.format,
            self.s_size,
            self.t_size,
            0,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let mut table = [(0u32, 0u32); SLOTS];
        let mut pos = OBJECT_HEADER;
        for (i, d) in [
            (0, Some(&self.texels)),
            (1, self.palette.as_ref()),
            (5, self.palette2.as_ref()),
        ] {
            if let Some(d) = d {
                table[i] = (d.len() as u32, pos as u32);
                pos += d.len();
            }
        }
        for (s, o) in table {
            out.extend_from_slice(&s.to_le_bytes());
            out.extend_from_slice(&o.to_le_bytes());
        }
        out.extend_from_slice(&self.texels);
        for p in [&self.palette, &self.palette2].into_iter().flatten() {
            out.extend_from_slice(p);
        }
        out
    }

    pub fn to_json(&self) -> Value {
        json!({
            "class": "TextureObject",
            "format": self.format,
            "width": self.width(),
            "height_code": self.height_code(),
            "rows": self.rows(),
            "texel_bytes": self.texels.len(),
            "palette_bytes": self.palette.as_ref().map(Vec::len),
            "palette2_bytes": self.palette2.as_ref().map(Vec::len),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Member {
    Object(TextureObject),
    Raw(Vec<u8>),
}

impl Member {
    fn bytes(&self) -> Vec<u8> {
        match self {
            Member::Object(o) => o.to_bytes(),
            Member::Raw(b) => b.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// An offset/size table padded to 16 bytes.
    Table,
    /// No table size; the three-member bitmap form.
    Plain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub name: Vec<u8>,
    pub form: Form,
    pub members: Vec<Member>,
    /// Zero bytes after the last member.
    pub tail: usize,
}

impl Container {
    pub fn parse(d: &[u8]) -> Result<Self> {
        let name = class_name(d)
            .filter(|n| CONTAINER_NAMES.contains(n))
            .ok_or(TexError::BadMagic)?
            .to_vec();
        let f = |o| u32_at(d, o, "container header");
        let (n, base, table, z) = (
            f(0x10)? as usize,
            f(0x14)? as usize,
            f(0x18)? as usize,
            f(0x1c)?,
        );
        if z != 0 {
            return Err(bad("container: reserved word is not zero"));
        }
        if n > d.len() / 8 {
            return Err(bad(format!("container: {n} members cannot fit")));
        }
        let form = if table == 0 {
            if base != 0x20 + 8 * n {
                return Err(bad("container: plain form base"));
            }
            Form::Plain
        } else {
            if table != (8 * n + 15) & !15 || base != 0x20 + table {
                return Err(bad(format!(
                    "container: table 0x{table:x} / base 0x{base:x} for {n} members"
                )));
            }
            Form::Table
        };
        let pad = d.get(0x20 + 8 * n..base).ok_or(TexError::Truncated {
            what: "member table",
            need: base,
            have: d.len(),
        })?;
        if pad.iter().any(|&b| b != 0) {
            return Err(bad("container: table padding is not zero"));
        }
        let spec = FixedRecordTableSpec::new(
            8,
            0x20,
            n,
            Some(IntFieldSpec::u32_le(0)),
            SizeMode::Stored(IntFieldSpec::u32_le(4)),
            TableTermination::Counted(n),
        )
        .with_offset_base(OffsetBase::Fixed(base as u64));
        let rows = parse_fixed_record_table(d, &spec).map_err(|err| match err {
            LayoutError::OutOfBounds {
                offset,
                size,
                data_len,
                ..
            } => TexError::Truncated {
                what: "member",
                need: (offset + size) as usize,
                have: data_len as usize,
            },
            other => bad(format!("container: {other}")),
        })?;
        let mut pos = 0usize;
        let mut members = Vec::with_capacity(n);
        for row in rows {
            let off = (row.offset as usize) - base;
            let size = row.size as usize;
            if off != pos {
                return Err(bad(format!(
                    "container: member {} is not contiguous",
                    row.index
                )));
            }
            let b = row.payload(d).unwrap_or(&[]);
            members.push(if class_name(b) == Some(OBJECT_NAME) {
                Member::Object(TextureObject::parse(b)?)
            } else {
                Member::Raw(b.to_vec())
            });
            pos += size;
        }
        let tail = &d[base + pos..];
        if tail.iter().any(|&b| b != 0) {
            return Err(bad("container: data after the last member"));
        }
        Ok(Self {
            name,
            form,
            members,
            tail: tail.len(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let bodies: Vec<Vec<u8>> = self.members.iter().map(Member::bytes).collect();
        let n = bodies.len();
        let (table, base) = match self.form {
            Form::Plain => (0, 0x20 + 8 * n),
            Form::Table => {
                let t = (8 * n + 15) & !15;
                (t, 0x20 + t)
            }
        };
        let mut header = name16(&self.name).to_vec();
        for v in [n, base, table, 0] {
            header.extend_from_slice(&(v as u32).to_le_bytes());
        }
        let spec = FixedRecordTableSpec::new(
            8,
            0x20,
            n,
            Some(IntFieldSpec::u32_le(0)),
            SizeMode::Stored(IntFieldSpec::u32_le(4)),
            TableTermination::Counted(n),
        )
        .with_offset_base(OffsetBase::Fixed(base as u64));
        let inputs: Vec<FixedRecordInput<'_>> = bodies
            .iter()
            .map(|b| FixedRecordInput {
                name: None,
                key: None,
                payload: b.as_slice(),
                record_template: None,
            })
            .collect();
        let mut out = pack_fixed_record_table(&spec, &PackPolicy::TIGHT, &header, &inputs)
            .expect("container fits in u32");
        if out.len() < base {
            out.resize(base, 0);
        }
        out.resize(out.len() + self.tail, 0);
        out
    }

    pub fn to_json(&self) -> Value {
        json!({
            "class": String::from_utf8_lossy(&self.name),
            "form": match self.form { Form::Table => "table", Form::Plain => "plain" },
            "tail": self.tail,
            "members": self.members.iter().map(|m| match m {
                Member::Object(o) => o.to_json(),
                Member::Raw(b) => json!({"raw_bytes": b.len()}),
            }).collect::<Vec<_>>(),
        })
    }
}

/// Either class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TexFile {
    Object(TextureObject),
    Container(Container),
}

impl TexFile {
    pub fn parse(d: &[u8]) -> Result<Self> {
        match class_name(d) {
            Some(OBJECT_NAME) => TextureObject::parse(d).map(TexFile::Object),
            Some(n) if CONTAINER_NAMES.contains(&n) => Container::parse(d).map(TexFile::Container),
            _ => Err(TexError::BadMagic),
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            TexFile::Object(o) => o.to_bytes(),
            TexFile::Container(c) => c.to_bytes(),
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            TexFile::Object(o) => o.to_json(),
            TexFile::Container(c) => c.to_json(),
        }
    }

    /// Every texture object, in member order.
    pub fn objects(&self) -> Vec<&TextureObject> {
        match self {
            TexFile::Object(o) => vec![o],
            TexFile::Container(c) => c
                .members
                .iter()
                .filter_map(|m| match m {
                    Member::Object(o) => Some(o),
                    Member::Raw(_) => None,
                })
                .collect(),
        }
    }
}
