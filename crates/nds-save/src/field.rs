//! Typed fields: definitions, identifiers, values, and region addressing.
#[allow(unused_imports)]
use crate::prelude::*;

use core::fmt;

use formatkit_core::{bytes_at, bytes_at_mut, Error, Result};
use serde_json::{json, Value as Json};

/// Storage type of a field. Integers are little-endian.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    U8,
    U16,
    U32,
    I8,
    I16,
    I32,
    /// One byte (or one bit in a bit range): zero is false.
    Bool,
    /// Fixed-size Latin-1 text, NUL-padded; a value fills the field up to its size.
    Text(usize),
    /// Fixed-size opaque bytes (also used for flag arrays).
    Bytes(usize),
}

impl FieldType {
    /// Stored size in bytes for a byte-addressed field.
    pub fn size(self) -> usize {
        match self {
            Self::U8 | Self::I8 | Self::Bool => 1,
            Self::U16 | Self::I16 => 2,
            Self::U32 | Self::I32 => 4,
            Self::Text(n) | Self::Bytes(n) => n,
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::U8 => "u8".into(),
            Self::U16 => "u16".into(),
            Self::U32 => "u32".into(),
            Self::I8 => "i8".into(),
            Self::I16 => "i16".into(),
            Self::I32 => "i32".into(),
            Self::Bool => "bool".into(),
            Self::Text(n) => format!("text[{n}]"),
            Self::Bytes(n) => format!("bytes[{n}]"),
        }
    }

    /// Parse a type label (`u8`, `u16`, `u32`, `i8`, `i16`, `i32`, `bool`, `text[N]`,
    /// `bytes[N]`).
    pub fn parse(s: &str) -> Result<Self> {
        let sized = |prefix: &str| -> Option<usize> {
            s.strip_prefix(prefix)?.strip_suffix(']')?.parse().ok()
        };
        Ok(match s {
            "u8" => Self::U8,
            "u16" => Self::U16,
            "u32" => Self::U32,
            "i8" => Self::I8,
            "i16" => Self::I16,
            "i32" => Self::I32,
            "bool" => Self::Bool,
            _ => {
                if let Some(n) = sized("text[") {
                    Self::Text(n)
                } else if let Some(n) = sized("bytes[") {
                    Self::Bytes(n)
                } else {
                    return Err(Error::Malformed(format!("unknown field type {s:?}")));
                }
            }
        })
    }
}

/// Where a field sits inside its region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loc {
    /// `type.size()` bytes at `offset`.
    Bytes { offset: usize },
    /// `width` bits starting at bit `bit` (LSB = 0) of the little-endian word at `offset`.
    Bits { offset: usize, bit: u32, width: u32 },
}

impl Loc {
    pub fn offset(self) -> usize {
        match self {
            Self::Bytes { offset } | Self::Bits { offset, .. } => offset,
        }
    }

    /// Bytes the field occupies, given its type.
    pub fn len(self, ty: FieldType) -> usize {
        match self {
            Self::Bytes { .. } => ty.size(),
            Self::Bits { bit, width, .. } => (bit + width).div_ceil(8) as usize,
        }
    }
}

/// A typed field value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    UInt(u64),
    Int(i64),
    Bool(bool),
    Text(String),
    Bytes(Vec<u8>),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UInt(v) => write!(f, "{v} (0x{v:x})"),
            Self::Int(v) => write!(f, "{v}"),
            Self::Bool(v) => write!(f, "{v}"),
            Self::Text(s) => write!(f, "{s:?}"),
            Self::Bytes(b) => f.write_str(&hex(b)),
        }
    }
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub(crate) fn unhex(s: &str) -> Result<Vec<u8>> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if !s.len().is_multiple_of(2) {
        return Err(Error::Malformed("hex string has odd length".into()));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&s[i..i + 2], 16)
                .map_err(|_| Error::Malformed(format!("bad hex {:?}", &s[i..i + 2])))
        })
        .collect()
}

pub(crate) fn parse_uint(s: &str) -> Result<u64> {
    let t = s.trim();
    let r = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u64::from_str_radix(h, 16)
    } else {
        t.parse()
    };
    r.map_err(|_| Error::Malformed(format!("bad integer {s:?}")))
}

impl Value {
    pub fn to_json(&self) -> Json {
        match self {
            Self::UInt(v) => json!(v),
            Self::Int(v) => json!(v),
            Self::Bool(v) => json!(v),
            Self::Text(s) => json!(s),
            Self::Bytes(b) => json!(hex(b)),
        }
    }

    /// The value a command-line string means for `ty`: integers in decimal or `0x` hex,
    /// `true`/`false`/`0`/`1` for booleans, text verbatim, bytes as hex.
    pub fn parse(ty: FieldType, s: &str) -> Result<Self> {
        Ok(match ty {
            FieldType::U8 | FieldType::U16 | FieldType::U32 => Self::UInt(parse_uint(s)?),
            FieldType::I8 | FieldType::I16 | FieldType::I32 => Self::Int(
                s.trim()
                    .parse()
                    .map_err(|_| Error::Malformed(format!("bad integer {s:?}")))?,
            ),
            FieldType::Bool => match s.trim() {
                "true" | "1" => Self::Bool(true),
                "false" | "0" => Self::Bool(false),
                _ => return Err(Error::Malformed(format!("bad boolean {s:?}"))),
            },
            FieldType::Text(_) => Self::Text(s.to_string()),
            FieldType::Bytes(_) => Self::Bytes(unhex(s)?),
        })
    }

    /// The value a JSON scalar means for `ty`.
    pub fn from_json(ty: FieldType, v: &Json) -> Result<Self> {
        match v {
            Json::String(s) => Self::parse(ty, s),
            Json::Bool(b) => Ok(Self::Bool(*b)),
            Json::Number(n) => match ty {
                FieldType::I8 | FieldType::I16 | FieldType::I32 => n
                    .as_i64()
                    .map(Self::Int)
                    .ok_or_else(|| Error::Malformed(format!("bad integer {n}"))),
                FieldType::Bool => Ok(Self::Bool(n.as_u64() != Some(0))),
                _ => n
                    .as_u64()
                    .map(Self::UInt)
                    .ok_or_else(|| Error::Malformed(format!("bad integer {n}"))),
            },
            _ => Err(Error::Malformed(format!("unsupported value {v}"))),
        }
    }
}

/// One field of a save: where it is, how it is typed, what it means and how we know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDef {
    /// Dotted name, unique within a map (`options.sound`).
    pub path: String,
    /// The family region the offset is relative to (`image`, `slot:*`, `copy:*/name`,
    /// `file:<id>`, `block:<n>`, ...). A `*` matches every instance of the region.
    pub region: String,
    pub loc: Loc,
    pub ty: FieldType,
    pub meaning: Option<String>,
    pub evidence: Option<String>,
    /// The value rule the reader enforces, if any. `None` means the reader accepts any
    /// value once the covering checksums are fixed ("unchecked").
    pub rule: Option<String>,
}

impl FieldDef {
    pub fn new(path: &str, region: &str, offset: usize, ty: FieldType) -> Self {
        Self {
            path: path.into(),
            region: region.into(),
            loc: Loc::Bytes { offset },
            ty,
            meaning: None,
            evidence: None,
            rule: None,
        }
    }

    pub fn bits(mut self, bit: u32, width: u32) -> Self {
        self.loc = Loc::Bits {
            offset: self.loc.offset(),
            bit,
            width,
        };
        self
    }

    pub fn meaning(mut self, m: &str) -> Self {
        self.meaning = Some(m.into());
        self
    }

    pub fn rule(mut self, r: &str) -> Self {
        self.rule = Some(r.into());
        self
    }

    /// Whether the region is instanced (`*`).
    pub fn is_instanced(&self) -> bool {
        self.region.contains('*')
    }

    pub fn to_json(&self) -> Json {
        let mut o = json!({
            "path": self.path,
            "region": self.region,
            "offset": self.loc.offset(),
            "type": self.ty.label(),
        });
        if let Loc::Bits { bit, width, .. } = self.loc {
            o["bits"] = json!([bit, width]);
        }
        for (k, v) in [
            ("meaning", &self.meaning),
            ("evidence", &self.evidence),
            ("rule", &self.rule),
        ] {
            if let Some(v) = v {
                o[k] = json!(v);
            }
        }
        o
    }

    /// Parse a map entry: `{"path", "region", "offset", "type", "bits"?: [bit, width],
    /// "meaning"?, "evidence"?, "rule"?}`. `offset` may be a number or a `0x` string.
    pub fn from_json(v: &Json) -> Result<Self> {
        let s = |k: &str| v.get(k).and_then(Json::as_str);
        let path = s("path").ok_or_else(|| Error::Malformed("field without path".into()))?;
        let region = s("region").unwrap_or("image");
        let offset = json_usize(v.get("offset"))
            .ok_or_else(|| Error::Malformed(format!("field {path}: bad offset")))?;
        let ty = FieldType::parse(
            s("type").ok_or_else(|| Error::Malformed(format!("field {path}: no type")))?,
        )?;
        let mut f = FieldDef::new(path, region, offset, ty);
        if let Some(b) = v.get("bits") {
            let (bit, width) = match b.as_array().map(Vec::as_slice) {
                Some([a, w]) => (a.as_u64(), w.as_u64()),
                _ => (None, None),
            };
            let (Some(bit), Some(width)) = (bit, width) else {
                return Err(Error::Malformed(format!("field {path}: bad bits")));
            };
            if width == 0 || width > 32 || bit + width > 64 {
                return Err(Error::Malformed(format!("field {path}: bad bit range")));
            }
            f = f.bits(bit as u32, width as u32);
        }
        f.meaning = s("meaning").map(str::to_string);
        f.evidence = s("evidence").map(str::to_string);
        f.rule = s("rule").map(str::to_string);
        if matches!(f.loc, Loc::Bits { .. })
            && matches!(ty, FieldType::Text(_) | FieldType::Bytes(_))
        {
            return Err(Error::Malformed(format!(
                "field {path}: a bit range needs an integer or bool type"
            )));
        }
        Ok(f)
    }
}

pub(crate) fn json_usize(v: Option<&Json>) -> Option<usize> {
    match v? {
        Json::Number(n) => n.as_u64().and_then(|x| usize::try_from(x).ok()),
        Json::String(s) => parse_uint(s).ok().and_then(|x| usize::try_from(x).ok()),
        _ => None,
    }
}

/// A field instance: a path, plus the region instance for instanced regions
/// (`flags.enabled[A]`, `name[2]`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FieldId {
    pub path: String,
    pub instance: Option<String>,
}

impl FieldId {
    pub fn new(path: &str, instance: Option<&str>) -> Self {
        Self {
            path: path.into(),
            instance: instance.map(str::to_string),
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.strip_suffix(']').and_then(|t| t.split_once('[')) {
            Some((p, i)) if !p.is_empty() && !i.is_empty() => Ok(Self::new(p, Some(i))),
            Some(_) => Err(Error::Malformed(format!("bad field id {s:?}"))),
            None => Ok(Self::new(s, None)),
        }
    }
}

impl fmt::Display for FieldId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.instance {
            Some(i) => write!(f, "{}[{i}]", self.path),
            None => f.write_str(&self.path),
        }
    }
}

/// A region resolved against a save: one or more contiguous spans that map region
/// offsets to absolute offsets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    pub spans: Vec<Span>,
}

/// Region bytes `[at, at + len)` live at absolute offset `abs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub at: usize,
    pub abs: usize,
    pub len: usize,
}

impl Region {
    pub fn single(abs: usize, len: usize) -> Self {
        Self {
            spans: vec![Span { at: 0, abs, len }],
        }
    }

    /// Absolute offset of region bytes `[off, off + len)`; they must lie in one span.
    pub fn locate(&self, off: usize, len: usize) -> Result<usize> {
        let end = off
            .checked_add(len)
            .ok_or_else(|| Error::Malformed("field offset overflows".into()))?;
        self.spans
            .iter()
            .find(|s| off >= s.at && end <= s.at + s.len)
            .map(|s| s.abs + (off - s.at))
            .ok_or_else(|| {
                Error::Malformed(format!(
                    "region bytes 0x{off:x}..0x{end:x} are not inside one stored span"
                ))
            })
    }
}

fn mask(width: u32) -> u64 {
    if width >= 64 {
        u64::MAX
    } else {
        (1u64 << width) - 1
    }
}

/// Decode a field stored at absolute offset `abs`.
pub(crate) fn decode(data: &[u8], abs: usize, loc: Loc, ty: FieldType) -> Result<Value> {
    let n = loc.len(ty);
    let b = bytes_at(data, abs, n)?;
    let word = |b: &[u8]| -> u64 {
        b.iter()
            .rev()
            .fold(0u64, |acc, &x| (acc << 8) | u64::from(x))
    };
    if let Loc::Bits { bit, width, .. } = loc {
        let v = (word(b) >> bit) & mask(width);
        return Ok(match ty {
            FieldType::Bool => Value::Bool(v != 0),
            FieldType::I8 | FieldType::I16 | FieldType::I32 => {
                let sh = 64 - width;
                Value::Int(((v << sh) as i64) >> sh)
            }
            _ => Value::UInt(v),
        });
    }
    Ok(match ty {
        FieldType::U8 | FieldType::U16 | FieldType::U32 => Value::UInt(word(b)),
        FieldType::I8 => Value::Int(i64::from(b[0] as i8)),
        FieldType::I16 => Value::Int(i64::from(i16::from_le_bytes([b[0], b[1]]))),
        FieldType::I32 => Value::Int(i64::from(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))),
        FieldType::Bool => Value::Bool(b[0] != 0),
        FieldType::Text(_) => {
            let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
            Value::Text(b[..end].iter().map(|&c| char::from(c)).collect())
        }
        FieldType::Bytes(_) => Value::Bytes(b.to_vec()),
    })
}

/// Encode `value` into the field stored at absolute offset `abs`.
pub(crate) fn encode(
    data: &mut [u8],
    abs: usize,
    loc: Loc,
    ty: FieldType,
    value: &Value,
) -> Result<()> {
    let n = loc.len(ty);
    let range_err =
        |v: &dyn fmt::Display| Error::Malformed(format!("value {v} does not fit {}", ty.label()));
    let int_bits = match loc {
        Loc::Bits { width, .. } => width,
        Loc::Bytes { .. } => (ty.size() * 8) as u32,
    };
    let raw: u64 = match (ty, value) {
        (FieldType::Bool, Value::Bool(b)) => u64::from(*b),
        (FieldType::Bool, Value::UInt(v)) if *v <= 1 => *v,
        (FieldType::U8 | FieldType::U16 | FieldType::U32, Value::UInt(v)) => {
            if *v > mask(int_bits) {
                return Err(range_err(v));
            }
            *v
        }
        (FieldType::I8 | FieldType::I16 | FieldType::I32, Value::Int(v)) => {
            let lo = -(1i64 << (int_bits - 1));
            let hi = (1i64 << (int_bits - 1)) - 1;
            if *v < lo || *v > hi {
                return Err(range_err(v));
            }
            (*v as u64) & mask(int_bits)
        }
        (FieldType::Text(size), Value::Text(s)) => {
            let mut bytes = Vec::with_capacity(size);
            for c in s.chars() {
                let c = u32::from(c);
                if c > 0xFF || c == 0 {
                    return Err(Error::Malformed(format!(
                        "text {s:?} is not NUL-free Latin-1"
                    )));
                }
                bytes.push(c as u8);
            }
            if bytes.len() > size {
                return Err(Error::Malformed(format!(
                    "text {s:?} is longer than {size} bytes"
                )));
            }
            bytes.resize(size, 0);
            bytes_at_mut(data, abs, size)?.copy_from_slice(&bytes);
            return Ok(());
        }
        (FieldType::Bytes(size), Value::Bytes(b)) => {
            if b.len() != size {
                return Err(Error::Malformed(format!(
                    "{} bytes given for a {size}-byte field",
                    b.len()
                )));
            }
            bytes_at_mut(data, abs, size)?.copy_from_slice(b);
            return Ok(());
        }
        (_, v) => {
            return Err(Error::Malformed(format!(
                "value {v} has the wrong kind for {}",
                ty.label()
            )))
        }
    };
    let b = bytes_at_mut(data, abs, n)?;
    let mut word = b
        .iter()
        .rev()
        .fold(0u64, |acc, &x| (acc << 8) | u64::from(x));
    match loc {
        Loc::Bits { bit, width, .. } => {
            word = (word & !(mask(width) << bit)) | (raw << bit);
        }
        Loc::Bytes { .. } => word = raw,
    }
    for (i, x) in b.iter_mut().enumerate() {
        *x = (word >> (8 * i)) as u8;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn ids_parse_and_print() {
        let id = FieldId::parse("a.b[X]").unwrap();
        assert_eq!(id, FieldId::new("a.b", Some("X")));
        assert_eq!(id.to_string(), "a.b[X]");
        assert_eq!(FieldId::parse("a").unwrap().instance, None);
        assert!(FieldId::parse("[x]").is_err());
    }

    #[test]
    fn bit_fields_touch_only_their_bits() {
        let mut d = vec![0b1010_0101u8, 0xFF];
        let loc = Loc::Bits {
            offset: 0,
            bit: 7,
            width: 1,
        };
        assert_eq!(
            decode(&d, 0, loc, FieldType::Bool).unwrap(),
            Value::Bool(true)
        );
        encode(&mut d, 0, loc, FieldType::Bool, &Value::Bool(false)).unwrap();
        assert_eq!(d, vec![0b0010_0101, 0xFF]);
        let loc = Loc::Bits {
            offset: 0,
            bit: 6,
            width: 4,
        };
        encode(&mut d, 0, loc, FieldType::U8, &Value::UInt(0xF)).unwrap();
        assert_eq!(d, vec![0b1110_0101, 0xFF]);
        assert!(encode(&mut d, 0, loc, FieldType::U8, &Value::UInt(16)).is_err());
    }

    #[test]
    fn text_pads_and_rejects_overflow() {
        let mut d = vec![0xAAu8; 6];
        encode(
            &mut d,
            1,
            Loc::Bytes { offset: 1 },
            FieldType::Text(4),
            &Value::Text("ab".into()),
        )
        .unwrap();
        assert_eq!(d, vec![0xAA, b'a', b'b', 0, 0, 0xAA]);
        assert!(encode(
            &mut d,
            1,
            Loc::Bytes { offset: 1 },
            FieldType::Text(4),
            &Value::Text("abcde".into())
        )
        .is_err());
    }

    #[test]
    fn integers_range_check() {
        let mut d = vec![0u8; 4];
        let l = Loc::Bytes { offset: 0 };
        assert!(encode(&mut d, 0, l, FieldType::U16, &Value::UInt(0x1_0000)).is_err());
        encode(&mut d, 0, l, FieldType::I16, &Value::Int(-2)).unwrap();
        assert_eq!(decode(&d, 0, l, FieldType::I16).unwrap(), Value::Int(-2));
        assert!(encode(&mut d, 0, l, FieldType::U8, &Value::Text("x".into())).is_err());
    }
}
