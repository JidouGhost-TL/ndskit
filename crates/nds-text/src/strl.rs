//! `.STRL` string tables (corpus-derived; four product families, 23 game codes in the
//! census, no official documentation).
//!
//! Layout (little endian), consistent over every corpus sample:
//! - `0x00` u32 version (1), `0x04` u32 language count (1), `0x08` u32 language hash,
//!   `0x0C` u32 0;
//! - a 0x80-byte descriptor area: `0x28` u32 record count, `0x48` u32 record table offset
//!   (0x90), `0x68` u32 string pool offset (record table end); the other bytes are zero
//!   in the corpus and are kept verbatim;
//! - records of 16 bytes: u32 string hash (ID), u32 byte size (terminator included),
//!   u32 offset into the pool, u32 extra (the record count in most titles, a constant in
//!   one family; kept verbatim);
//! - the pool: UTF-16LE strings, each ending in a zero unit, packed in record order.
#[allow(unused_imports)]
use crate::prelude::*;
use crate::encoding::TextEncoding;
use crate::message::{Codec, Message, TagStyle};
use formatkit_core::{Error, Result};
use formatkit_layout::{
    pack_fixed_record_table, FixedRecordInput, FixedRecordTableSpec, IntFieldSpec, OffsetBase,
    PackPolicy, SizeMode, TableParseOptions, TableTermination,
};

pub const HEADER_SIZE: usize = 0x90;
const MAX_RECORDS: usize = 1 << 20;

const STRL_SPEC: FixedRecordTableSpec = FixedRecordTableSpec::new(
    16,
    HEADER_SIZE,
    MAX_RECORDS,
    Some(IntFieldSpec::u32_le(8)),
    SizeMode::Stored(IntFieldSpec::u32_le(4)),
    TableTermination::Counted(0),
)
.with_offset_base(OffsetBase::TableEnd)
.with_key_field(IntFieldSpec::u32_le(0));

/// One record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub id: u32,
    pub extra: u32,
    pub text: Message,
}

/// A parsed `.STRL` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Strl {
    /// The 0x90-byte header, verbatim (count and offsets are rewritten on write).
    pub header: Vec<u8>,
    pub records: Vec<Record>,
}

fn u32_at(d: &[u8], o: usize) -> Result<u32> {
    d.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or(Error::Truncated {
            offset: o,
            needed: 4,
            available: d.len().saturating_sub(o),
        })
}

/// Quick check: version 1, one language, the record table at 0x90.
pub fn is_strl(d: &[u8]) -> bool {
    d.len() >= HEADER_SIZE
        && u32_at(d, 0).ok() == Some(1)
        && u32_at(d, 4).ok() == Some(1)
        && u32_at(d, 0x48).ok() == Some(HEADER_SIZE as u32)
}

impl Strl {
    pub fn parse(d: &[u8]) -> Result<Self> {
        if !is_strl(d) {
            return Err(Error::Malformed(
                "not a STRL file (version/languages/table offset)".into(),
            ));
        }
        let n = u32_at(d, 0x28)? as usize;
        if n > MAX_RECORDS {
            return Err(Error::ResourceLimit {
                resource: "records",
                requested: n as u64,
                limit: MAX_RECORDS as u64,
            });
        }
        let pool = u32_at(d, 0x68)? as usize;
        if pool != HEADER_SIZE + 16 * n || pool > d.len() {
            return Err(Error::InvalidField {
                what: "STRL pool offset",
                value: pool as u64,
            });
        }
        let rows = STRL_SPEC
            .parse_with(d, TableParseOptions::new().with_count(n))
            .map_err(|e| Error::Malformed(format!("STRL: {e}")))?;
        let codec = Codec::new(TextEncoding::Utf16Le, TagStyle::None);
        let mut expect = 0usize;
        let mut records = Vec::with_capacity(n);
        for row in rows {
            let id = row.key.unwrap_or(0) as u32;
            let size = row.size as usize;
            let off = (row.offset as usize) - pool;
            let extra = u32_at(d, row.record_offset + 12)?;
            if off != expect || size < 2 || !size.is_multiple_of(2) {
                return Err(Error::Malformed(format!(
                    "record {}: offset {off:#x} size {size:#x} (expected offset {expect:#x})",
                    row.index
                )));
            }
            let s = row.payload(d).ok_or(Error::Malformed(format!(
                "record {}: string outside file",
                row.index
            )))?;
            if s[size - 2..] != [0, 0] {
                return Err(Error::Malformed(format!(
                    "record {}: no terminator",
                    row.index
                )));
            }
            records.push(Record {
                id,
                extra,
                text: codec.decode_all(&s[..size - 2]),
            });
            expect = off + size;
        }
        if pool + expect != d.len() {
            return Err(Error::Trailing(d.len().saturating_sub(pool + expect)));
        }
        Ok(Strl {
            header: d[..HEADER_SIZE].to_vec(),
            records,
        })
    }

    /// Write (byte-identical for an unedited parse; the pool is always packed in record
    /// order, as every corpus file is).
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let codec = Codec::new(TextEncoding::Utf16Le, TagStyle::None);
        let n = self.records.len();
        let mut header = self.header.clone();
        header.resize(HEADER_SIZE, 0);
        header[0x28..0x2C].copy_from_slice(&(n as u32).to_le_bytes());
        header[0x48..0x4C].copy_from_slice(&(HEADER_SIZE as u32).to_le_bytes());
        header[0x68..0x6C].copy_from_slice(&((HEADER_SIZE + 16 * n) as u32).to_le_bytes());
        let encoded: Vec<Vec<u8>> = self
            .records
            .iter()
            .map(|r| codec.encode_terminated(&r.text))
            .collect::<Result<_>>()?;
        let templates: Vec<[u8; 16]> = self
            .records
            .iter()
            .map(|r| {
                let mut t = [0u8; 16];
                t[12..16].copy_from_slice(&r.extra.to_le_bytes());
                t
            })
            .collect();
        let inputs: Vec<FixedRecordInput<'_>> = self
            .records
            .iter()
            .enumerate()
            .map(|(i, r)| FixedRecordInput {
                name: None,
                key: Some(u64::from(r.id)),
                payload: encoded[i].as_slice(),
                record_template: Some(templates[i].as_slice()),
            })
            .collect();
        pack_fixed_record_table(&STRL_SPEC, &PackPolicy::TIGHT, &header, &inputs)
            .map_err(|e| Error::Malformed(format!("STRL pack: {e}")))
    }

    /// Language hash from the header.
    pub fn language(&self) -> u32 {
        u32_at(&self.header, 8).unwrap_or(0)
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "format": "STRL",
            "language": format!("{:#010x}", self.language()),
            "records": self.records.iter().map(|r| serde_json::json!({
                "id": format!("{:#010x}", r.id), "extra": r.extra, "text": r.text.to_escaped(),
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
    fn roundtrip_and_edit() {
        let mut s = Strl {
            header: {
                let mut h = vec![0u8; HEADER_SIZE];
                h[0] = 1;
                h[4] = 1;
                h
            },
            records: vec![
                Record {
                    id: 7,
                    extra: 2,
                    text: Message::from_escaped("Hello").unwrap(),
                },
                Record {
                    id: 9,
                    extra: 2,
                    text: Message::from_escaped("World").unwrap(),
                },
            ],
        };
        let b = s.to_bytes().unwrap();
        let p = Strl::parse(&b).unwrap();
        assert_eq!(p, {
            let mut x = s.clone();
            x.header = b[..HEADER_SIZE].to_vec();
            x
        });
        assert_eq!(p.to_bytes().unwrap(), b);
        s.records[0].text = Message::from_escaped("Hello there").unwrap();
        let e = Strl::parse(&s.to_bytes().unwrap()).unwrap();
        assert_eq!(e.records[0].text.plain(), "Hello there");
    }
}
