//! `GNAL` (`'LANG'` as a little-endian u32) localisation files (corpus-derived; one
//! engine family, 13 game codes / 7 products, no official documentation).
//!
//! Layout: `"GNAL"`, u32 entry count, then the entries. Two entry headers occur:
//! - [`Variant::Wide`] (six product families): u32 ID/flags (mostly 0), u32 line count;
//! - [`Variant::Compact`] (one family): u8 flag (0), u16 line count.
//!
//! Each line is a u32 length in code units followed by that many units (no
//! terminator). Units are 16-bit (UTF-16LE) or 8-bit (CP1252) per file. The parser
//! accepts the first (variant, unit) reading that consumes the file exactly: wide UTF-16,
//! wide 8-bit, compact 8-bit, compact UTF-16. A third shape (a 12-byte header whose
//! third word counts a first section of entries with an extra field; one family) is
//! rejected as unsupported.
#[allow(unused_imports)]
use crate::prelude::*;
use crate::encoding::TextEncoding;
use crate::message::{Codec, Message, TagStyle};
use formatkit_core::{Error, Result};

const MAX_ENTRIES: usize = 1 << 20;
const MAX_LINES: usize = 1 << 16;

/// Entry header shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    /// u32 ID, u32 line count.
    Wide,
    /// u8 flag, u16 line count.
    Compact,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: u32,
    pub lines: Vec<Message>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gnal {
    pub variant: Variant,
    pub encoding: TextEncoding,
    pub entries: Vec<Entry>,
}

pub fn is_gnal(d: &[u8]) -> bool {
    d.starts_with(b"GNAL")
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn parse_with(d: &[u8], variant: Variant, enc: TextEncoding) -> Option<Gnal> {
    let n = u32_at(d, 4)? as usize;
    if n > MAX_ENTRIES {
        return None;
    }
    let unit = enc.unit();
    let codec = Codec::new(enc, TagStyle::None);
    let mut o = 8usize;
    let mut entries = Vec::with_capacity(n.min(4096));
    for _ in 0..n {
        let (id, nl) = match variant {
            Variant::Wide => {
                let v = (u32_at(d, o)?, u32_at(d, o + 4)? as usize);
                o += 8;
                v
            }
            Variant::Compact => {
                let v = (
                    *d.get(o)? as u32,
                    u16::from_le_bytes([*d.get(o + 1)?, *d.get(o + 2)?]) as usize,
                );
                o += 3;
                v
            }
        };
        if nl > MAX_LINES {
            return None;
        }
        let mut lines = Vec::with_capacity(nl);
        for _ in 0..nl {
            let len = u32_at(d, o)? as usize;
            let bytes = d.get(o + 4..(o + 4).checked_add(len.checked_mul(unit)?)?)?;
            lines.push(codec.decode_all(bytes));
            o += 4 + bytes.len();
        }
        entries.push(Entry { id, lines });
    }
    (o == d.len()).then_some(Gnal {
        variant,
        encoding: enc,
        entries,
    })
}

impl Gnal {
    pub fn parse(d: &[u8]) -> Result<Self> {
        if !is_gnal(d) {
            return Err(Error::BadMagic {
                offset: 0,
                expected: u32::from_be_bytes(*b"GNAL"),
                found: u32_at(d, 0).unwrap_or(0).swap_bytes(),
            });
        }
        parse_with(d, Variant::Wide, TextEncoding::Utf16Le)
            .or_else(|| parse_with(d, Variant::Wide, TextEncoding::Cp1252))
            .or_else(|| parse_with(d, Variant::Compact, TextEncoding::Cp1252))
            .or_else(|| parse_with(d, Variant::Compact, TextEncoding::Utf16Le))
            .ok_or_else(|| {
                Error::Unsupported("GNAL variant (entries do not consume the file)".into())
            })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let codec = Codec::new(self.encoding, TagStyle::None);
        let mut out = b"GNAL".to_vec();
        out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for e in &self.entries {
            match self.variant {
                Variant::Wide => {
                    out.extend_from_slice(&e.id.to_le_bytes());
                    out.extend_from_slice(&(e.lines.len() as u32).to_le_bytes());
                }
                Variant::Compact => {
                    out.push(e.id as u8);
                    let n = u16::try_from(e.lines.len()).map_err(|_| Error::InvalidField {
                        what: "GNAL line count",
                        value: e.lines.len() as u64,
                    })?;
                    out.extend_from_slice(&n.to_le_bytes());
                }
            }
            for l in &e.lines {
                let b = codec.encode(l)?;
                out.extend_from_slice(&((b.len() / self.encoding.unit()) as u32).to_le_bytes());
                out.extend(b);
            }
        }
        Ok(out)
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "format": "GNAL",
            "variant": format!("{:?}", self.variant),
            "encoding": self.encoding.name(),
            "entries": self.entries.iter().map(|e| serde_json::json!({
                "id": e.id,
                "lines": e.lines.iter().map(|l| l.to_escaped()).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn roundtrip_both_units() {
        for (variant, enc) in [
            (Variant::Wide, TextEncoding::Utf16Le),
            (Variant::Wide, TextEncoding::Cp1252),
            (Variant::Compact, TextEncoding::Cp1252),
        ] {
            let g = Gnal {
                variant,
                encoding: enc,
                entries: vec![
                    Entry {
                        id: 0,
                        lines: vec![Message::from_escaped("Checkpoint reached!").unwrap()],
                    },
                    Entry {
                        id: 2,
                        lines: vec![
                            Message::from_escaped("Tap and hold").unwrap(),
                            Message::from_escaped("the button.").unwrap(),
                        ],
                    },
                ],
            };
            let b = g.to_bytes().unwrap();
            let p = Gnal::parse(&b).unwrap();
            assert_eq!(p.to_bytes().unwrap(), b);
            assert_eq!(p.entries[1].lines[1].plain(), "the button.");
        }
    }
}
