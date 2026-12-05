//! Record packs that carry the `SDAT` signature without a NITRO-System header
//! (corpus-derived; one product's `.spdat` "spot data" file). Not a sound archive: the
//! signature is followed by the file size, not the `0xFEFF` byte-order mark.
//!
//! ```text
//! 0x00 "SDAT"  u32 fileSize  u32 version (1)  u32 dataStart  u32 dataStart - 0x10
//!      u32 count
//! 0x18 count x { u16 id, u16 kind, u32 offset }      (offsets ascending)
//!      zero padding up to dataStart
//!      records, back to back to fileSize: { u16 id, u16 kind, u32 size, payload }
//! ```
//!
//! Each record repeats its index entry's `id` and `kind`, and `size` counts the 8-byte
//! record header. The parser requires every one of those relations, so the file is
//! rebuilt from the records alone.

#[allow(unused_imports)]
use crate::prelude::*;
use crate::{err, u32le, Result};
use formatkit_layout::{iter_chunk_stream, ChunkSizeMode, ChunkStreamSpec, IntFieldSpec};

pub const SIGNATURE: &[u8; 4] = b"SDAT";
const HEADER: usize = 0x18;
const MAX_RECORDS: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub id: u16,
    pub kind: u16,
    /// Bytes after the 8-byte record header.
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotData {
    pub version: u32,
    /// Zero bytes between the index and the first record.
    pub index_padding: usize,
    pub records: Vec<Record>,
}

fn u16le(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}

impl SpotData {
    /// `"SDAT"` followed by the file size (a NITRO sound archive has `FF FE` there).
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= HEADER && d.starts_with(SIGNATURE) && u32le(d, 4).ok() == Some(d.len() as u32)
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return err("not an SDAT record pack");
        }
        let version = u32le(d, 8)?;
        let start = u32le(d, 12)? as usize;
        let count = u32le(d, 20)? as usize;
        if count > MAX_RECORDS || u32le(d, 16)? as usize + 0x10 != start {
            return err("SDAT record pack: header words disagree");
        }
        let index_end = HEADER + 8 * count;
        if index_end > start || start > d.len() || d[index_end..start].iter().any(|&b| b != 0) {
            return err("SDAT record pack: index does not end in zero padding at dataStart");
        }
        let spec = ChunkStreamSpec::new(
            start,
            8,
            IntFieldSpec::u32_le(4),
            ChunkSizeMode::IncludesHeader,
            MAX_RECORDS,
        )
        .with_exact_chunks(count);
        let mut records = Vec::with_capacity(count);
        let mut pos = start;
        for (i, chunk) in iter_chunk_stream(d, &spec)
            .map_err(|_| crate::ArchiveError("SDAT record pack: invalid chunk stream".into()))?
            .enumerate()
        {
            let chunk = chunk.map_err(|_| {
                crate::ArchiveError(format!("SDAT record pack: record {i} header disagrees"))
            })?;
            let e = HEADER + 8 * i;
            let (id, kind, off) = (u16le(d, e), u16le(d, e + 2), u32le(d, e + 4)? as usize);
            if off != chunk.header_offset {
                return err(format!("SDAT record pack: record {i} is not back to back"));
            }
            if u16le(d, chunk.header_offset) != id || u16le(d, chunk.header_offset + 2) != kind {
                return err(format!("SDAT record pack: record {i} header disagrees"));
            }
            let payload = chunk
                .payload(d)
                .ok_or_else(|| {
                    crate::ArchiveError(format!("SDAT record pack: record {i} header disagrees"))
                })?
                .to_vec();
            records.push(Record { id, kind, payload });
            pos = chunk.payload_offset + chunk.payload_size;
        }
        if pos != d.len() {
            return err("SDAT record pack: records do not end at fileSize");
        }
        Ok(Self {
            version,
            index_padding: start - index_end,
            records,
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let n = self.records.len();
        let start = HEADER + 8 * n + self.index_padding;
        let total = start
            + self
                .records
                .iter()
                .map(|r| 8 + r.payload.len())
                .sum::<usize>();
        let w = |v: usize| (v as u32).to_le_bytes();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(SIGNATURE);
        out.extend_from_slice(&w(total));
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&w(start));
        out.extend_from_slice(&w(start - 0x10));
        out.extend_from_slice(&w(n));
        let mut off = start;
        for r in &self.records {
            out.extend_from_slice(&r.id.to_le_bytes());
            out.extend_from_slice(&r.kind.to_le_bytes());
            out.extend_from_slice(&w(off));
            off += 8 + r.payload.len();
        }
        out.resize(start, 0);
        for r in &self.records {
            out.extend_from_slice(&r.id.to_le_bytes());
            out.extend_from_slice(&r.kind.to_le_bytes());
            out.extend_from_slice(&w(8 + r.payload.len()));
            out.extend_from_slice(&r.payload);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let s = SpotData {
            version: 1,
            index_padding: 8,
            records: vec![
                Record {
                    id: 1,
                    kind: 0x2101,
                    payload: b"SA010001".to_vec(),
                },
                Record {
                    id: 0x15,
                    kind: 0x2102,
                    payload: vec![7; 5],
                },
            ],
        };
        let b = s.to_bytes().unwrap();
        assert!(SpotData::probe(&b));
        assert_eq!(SpotData::parse(&b).unwrap(), s);
        let mut bad = b.clone();
        bad[HEADER + 8] ^= 1; // second entry's id no longer matches its record
        assert!(SpotData::parse(&bad).is_err());
        // A NITRO sound archive is not this format.
        assert!(!SpotData::probe(
            b"SDAT\xff\xfe\x00\x01\x40\x00\x00\x00\x40\x00\x04\x00\0\0\0\0\0\0\0\0"
        ));
    }
}
