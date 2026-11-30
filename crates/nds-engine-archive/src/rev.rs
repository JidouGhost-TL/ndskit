//! `.REV` chunk files: one engine's scenes, text tables, archives and databases.
//!
//! The layout comes from the engine's chunk reader in our decompiles and was checked on
//! every corpus file. The reader keeps a cursor and an end; it yields a chunk while
//! `cursor + 8 < end` (reading a u32 tag and a u32 payload size), clamps payload reads
//! to `start + 8 + size`, and moves to the next chunk at `start + 8 + ((size + 3) & !3)`.
//! The first chunk is the `.REV` header: u16 kind, u16 family, then a NUL-terminated
//! name the reader copies (up to 0x100 bytes); its size is `8 + name length`.
//!
//! ```text
//! ".REV" u32 size | u16 kind | u16 family | u32 name_len | name[name_len] | pad
//! { tag[4] | u32 size | payload[size] | zero pad to 4 } ...
//! tail: fewer than 8 bytes the reader never visits (kept verbatim)
//! ```
//!
//! Payloads (sphere tables, string tables, nested archives) stay opaque.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{err, u16le, u32le, ArchiveError, Result};
use formatkit_layout::{
    pack_chunk_stream, parse_chunk_stream, ChunkInput, ChunkSizeMode, ChunkStreamSpec,
    IntFieldSpec, PackPolicy,
};

pub const MAGIC: &[u8; 4] = b".REV";
/// The longest name the header reader copies.
pub const MAX_NAME: usize = 0x100;
const MAX_CHUNKS: usize = 1 << 20;

const SPEC: ChunkStreamSpec = ChunkStreamSpec::new(
    0,
    8,
    IntFieldSpec::u32_le(4),
    ChunkSizeMode::PayloadOnly,
    MAX_CHUNKS,
)
.with_tag(0, 4)
.with_alignment(4)
.with_require_eof_closure(false);

/// Zero padding to 4 after every payload, the last one included.
const POLICY: PackPolicy = PackPolicy {
    pad_final_entry: true,
    ..PackPolicy::TIGHT
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevChunk {
    pub tag: [u8; 4],
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rev {
    pub kind: u16,
    pub family: u16,
    /// The stored name bytes (`name_len` of them, NUL included).
    pub name: Vec<u8>,
    /// The chunks after the header, in file order.
    pub chunks: Vec<RevChunk>,
    /// Bytes after the last chunk that the reader never visits (fewer than 8).
    pub tail: Vec<u8>,
}

impl Rev {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= 16 && d.starts_with(MAGIC)
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return err("not a .REV file");
        }
        let entries =
            parse_chunk_stream(d, &SPEC).map_err(|e| ArchiveError(format!(".REV: {e}")))?;
        let Some(first) = entries.first() else {
            return err(".REV: no chunks");
        };
        if first.tag != MAGIC {
            return err(".REV: the first chunk is not the header");
        }
        let h = first
            .payload(d)
            .ok_or_else(|| ArchiveError(".REV: header out of range".into()))?;
        if h.len() < 8 {
            return err(".REV: header payload shorter than 8 bytes");
        }
        let name_len = u32le(h, 4)? as usize;
        if name_len == 0 || name_len > MAX_NAME || h.len() != 8 + name_len {
            return err(format!(
                ".REV: header size {} does not hold a {name_len}-byte name",
                h.len()
            ));
        }
        let name = h[8..].to_vec();
        if name.last() != Some(&0)
            || !name[..name_len - 1]
                .iter()
                .all(|c| (0x20..0x7f).contains(c))
        {
            return err(".REV: header name is not printable NUL-terminated text");
        }
        let mut end = 0;
        let mut chunks = Vec::with_capacity(entries.len() - 1);
        for (i, e) in entries.iter().enumerate() {
            let p = e
                .payload(d)
                .ok_or_else(|| ArchiveError(".REV: chunk out of range".into()))?;
            if !e.tag.iter().all(|c| (0x20..0x7f).contains(c)) {
                return err(format!(".REV: chunk {i} tag is not printable"));
            }
            let pay_end = e.payload_offset + e.payload_size;
            let next = crate::align(pay_end, 4);
            if next > d.len() {
                return err(".REV: last chunk is not padded to 4 bytes");
            }
            if d[pay_end..next].iter().any(|&b| b != 0) {
                return err(format!(".REV: chunk {i} padding is not zero"));
            }
            end = next;
            if i > 0 {
                let mut tag = [0u8; 4];
                tag.copy_from_slice(&e.tag);
                chunks.push(RevChunk {
                    tag,
                    payload: p.to_vec(),
                });
            }
        }
        let tail = d[end..].to_vec();
        if tail.len() >= 8 {
            return err(".REV: trailing bytes after the chunk stream");
        }
        if chunks.is_empty() {
            return err(".REV: only a header chunk");
        }
        Ok(Rev {
            kind: u16le(h, 0)?,
            family: u16le(h, 2)?,
            name,
            chunks,
            tail,
        })
    }

    /// The header name without its NUL.
    pub fn name_str(&self) -> String {
        String::from_utf8_lossy(self.name.strip_suffix(&[0]).unwrap_or(&self.name)).into_owned()
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        if self.name.is_empty() || self.name.len() > MAX_NAME || self.tail.len() >= 8 {
            return err(".REV: name or tail length out of range");
        }
        let mut head = Vec::with_capacity(8 + self.name.len());
        head.extend_from_slice(&self.kind.to_le_bytes());
        head.extend_from_slice(&self.family.to_le_bytes());
        head.extend_from_slice(&(self.name.len() as u32).to_le_bytes());
        head.extend_from_slice(&self.name);
        let mut inputs = vec![ChunkInput {
            tag: MAGIC,
            payload: &head,
            header_template: None,
            trailer: None,
        }];
        inputs.extend(self.chunks.iter().map(|c| ChunkInput {
            tag: &c.tag,
            payload: &c.payload,
            header_template: None,
            trailer: None,
        }));
        let mut out = pack_chunk_stream(&SPEC, &POLICY, &[], &inputs)
            .map_err(|e| ArchiveError(format!(".REV: {e}")))?;
        out.extend_from_slice(&self.tail);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::prelude::*;

    fn sample(tail: &[u8]) -> Vec<u8> {
        let r = Rev {
            kind: 1,
            family: 7,
            name: b"Scene V1\0".to_vec(),
            chunks: vec![
                RevChunk {
                    tag: *b"HNCS",
                    payload: vec![1; 12],
                },
                RevChunk {
                    tag: *b"SPHS",
                    payload: vec![2; 5],
                },
            ],
            tail: tail.to_vec(),
        };
        r.to_bytes().unwrap()
    }

    #[test]
    fn round_trips() {
        for tail in [&[][..], &[0x51, 0, 0x52, 0][..]] {
            let d = sample(tail);
            let r = Rev::parse(&d).unwrap();
            assert_eq!(r.to_bytes().unwrap(), d);
            assert_eq!(r.chunks.len(), 2);
            assert_eq!(r.name_str(), "Scene V1");
            assert_eq!(r.tail, tail);
        }
    }

    #[test]
    fn rejects_malformed() {
        let d = sample(&[]);
        assert!(Rev::parse(&d[..d.len() - 1]).is_err());
        let mut bad_pad = d.clone();
        let n = bad_pad.len();
        bad_pad[n - 1] = 9;
        assert!(Rev::parse(&bad_pad).is_err());
        let mut bad_name = d.clone();
        bad_name[12] = 200;
        assert!(Rev::parse(&bad_name).is_err());
        let mut long_tail = d.clone();
        long_tail.extend_from_slice(&[1; 9]);
        assert!(Rev::parse(&long_tail).is_err());
        assert!(Rev::parse(b".REV").is_err());
        assert!(Rev::parse(&[0x2e; 64]).is_err());
    }
}
