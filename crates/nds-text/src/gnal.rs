//! `GNAL` (`'LANG'` as a little-endian u32) localisation files (corpus-derived; one
//! engine family, 13 game codes / 7 products, no official documentation).
//!
//! Layout: `"GNAL"`, u32 count, then the entries. Three shapes occur:
//! - [`Variant::Wide`] (six product families): u32 ID/flags (mostly 0), u32 line count;
//! - [`Variant::Compact`] (one family): u8 flag (0), u16 line count;
//! - [`Variant::Categorized`] (one family): the count is a number of categories, and
//!   each category is a u32 entry count followed by that many wide entries. The
//!   family ships the header that names the categories and their texts as enums
//!   (one enum per category, each ending in a count member), and every category's
//!   entry count equals its enum's size.
//!
//! Each line is a u32 length in code units followed by that many units (no
//! terminator). Units are 16-bit (UTF-16LE) or 8-bit (CP1252) per file. The parser
//! accepts the first (shape, unit) reading that consumes the file exactly: wide UTF-16,
//! wide 8-bit, compact 8-bit, compact UTF-16, categorized 8-bit, categorized UTF-16.
//! Failing that, it accepts the reading (with at least one entry) that ends closest to
//! the end of the file and keeps the bytes after its last entry verbatim
//! ([`Gnal::trailing`]): files of the compact family rewritten in place with a shorter
//! text keep the old file's tail, which the count-driven reader never reaches.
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
    /// Categories of wide entries, each a u32 entry count then its entries.
    Categorized,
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
    /// [`Variant::Categorized`]: the number of entries in each category, in order
    /// (they sum to the number of entries); empty for the other shapes.
    pub categories: Vec<u32>,
    /// Bytes after the last entry, kept verbatim (normally empty).
    pub trailing: Vec<u8>,
}

pub fn is_gnal(d: &[u8]) -> bool {
    d.starts_with(b"GNAL")
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_entry(
    d: &[u8],
    o: &mut usize,
    variant: Variant,
    unit: usize,
    codec: &Codec,
) -> Option<Entry> {
    let (id, nl) = match variant {
        Variant::Wide | Variant::Categorized => {
            let v = (u32_at(d, *o)?, u32_at(d, *o + 4)? as usize);
            *o += 8;
            v
        }
        Variant::Compact => {
            let v = (
                *d.get(*o)? as u32,
                u16::from_le_bytes([*d.get(*o + 1)?, *d.get(*o + 2)?]) as usize,
            );
            *o += 3;
            v
        }
    };
    if nl > MAX_LINES {
        return None;
    }
    let mut lines = Vec::with_capacity(nl);
    for _ in 0..nl {
        let len = u32_at(d, *o)? as usize;
        let bytes = d.get(*o + 4..(*o + 4).checked_add(len.checked_mul(unit)?)?)?;
        lines.push(codec.decode_all(bytes));
        *o += 4 + bytes.len();
    }
    Some(Entry { id, lines })
}

/// One reading; the entries end at `o`, possibly before the end of the file.
fn parse_with(d: &[u8], variant: Variant, enc: TextEncoding) -> Option<Gnal> {
    let n = u32_at(d, 4)? as usize;
    if n > MAX_ENTRIES {
        return None;
    }
    let unit = enc.unit();
    let codec = Codec::new(enc, TagStyle::None);
    let mut o = 8usize;
    let mut entries = Vec::with_capacity(n.min(4096));
    let mut categories = Vec::new();
    if variant == Variant::Categorized {
        for _ in 0..n {
            let k = u32_at(d, o)?;
            o += 4;
            if entries.len() + k as usize > MAX_ENTRIES {
                return None;
            }
            for _ in 0..k {
                entries.push(read_entry(d, &mut o, variant, unit, &codec)?);
            }
            categories.push(k);
        }
    } else {
        for _ in 0..n {
            entries.push(read_entry(d, &mut o, variant, unit, &codec)?);
        }
    }
    Some(Gnal {
        variant,
        encoding: enc,
        entries,
        categories,
        trailing: d[o..].to_vec(),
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
        const READINGS: [(Variant, TextEncoding); 6] = [
            (Variant::Wide, TextEncoding::Utf16Le),
            (Variant::Wide, TextEncoding::Cp1252),
            (Variant::Compact, TextEncoding::Cp1252),
            (Variant::Compact, TextEncoding::Utf16Le),
            (Variant::Categorized, TextEncoding::Cp1252),
            (Variant::Categorized, TextEncoding::Utf16Le),
        ];
        let readings: Vec<Gnal> = READINGS
            .iter()
            .filter_map(|&(v, e)| parse_with(d, v, e))
            .collect();
        if let Some(i) = readings.iter().position(|g| g.trailing.is_empty()) {
            return Ok(readings.into_iter().nth(i).unwrap());
        }
        // No exact reading: the one with entries whose entries reach furthest.
        readings
            .into_iter()
            .filter(|g| !g.entries.is_empty())
            .min_by_key(|g| g.trailing.len())
            .ok_or_else(|| {
                Error::Unsupported("GNAL variant (entries do not consume the file)".into())
            })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let codec = Codec::new(self.encoding, TagStyle::None);
        let mut out = b"GNAL".to_vec();
        // Category starts (entry index -> category entry count), categorized only.
        let mut starts = alloc::collections::BTreeMap::new();
        if self.variant == Variant::Categorized {
            let total: u64 = self.categories.iter().map(|&k| u64::from(k)).sum();
            if total != self.entries.len() as u64 {
                return Err(Error::InvalidField {
                    what: "GNAL category entry counts",
                    value: total,
                });
            }
            out.extend_from_slice(&(self.categories.len() as u32).to_le_bytes());
            let mut at = 0usize;
            for &k in &self.categories {
                starts.entry(at).or_insert_with(Vec::new).push(k);
                at += k as usize;
            }
        } else {
            out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        }
        for (i, e) in self.entries.iter().enumerate() {
            for k in starts.remove(&i).unwrap_or_default() {
                out.extend_from_slice(&k.to_le_bytes());
            }
            match self.variant {
                Variant::Wide | Variant::Categorized => {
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
        // Empty categories after the last entry.
        for k in starts.into_values().flatten() {
            out.extend_from_slice(&k.to_le_bytes());
        }
        out.extend_from_slice(&self.trailing);
        Ok(out)
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "format": "GNAL",
            "variant": format!("{:?}", self.variant),
            "encoding": self.encoding.name(),
            "categories": self.categories,
            "trailing_len": self.trailing.len(),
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
            (Variant::Categorized, TextEncoding::Cp1252),
        ] {
            let g = Gnal {
                variant,
                encoding: enc,
                categories: if variant == Variant::Categorized {
                    vec![1, 0, 1]
                } else {
                    vec![]
                },
                trailing: vec![],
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
