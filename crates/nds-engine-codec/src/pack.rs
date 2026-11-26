//! `PACK` files: a 16-byte header in front of one tag-`0x10` LZ stream, possibly one
//! part of a decoded object split across several files.
//!
//! Layout (little-endian), as read by the engine's file loader, which compares the four
//! characters, allocates `total` bytes, runs the hardware LZ decoder on `+0x10` and
//! advances its output by `part`; while `more` is set it opens the next part, named
//! after the first file with `.f2`, `.f3`, … appended:
//!
//! | offset | size | field                                              |
//! |--------|------|----------------------------------------------------|
//! | 0x0    | 4    | magic `"PACK"`                                     |
//! | 0x4    | 4    | `more`: 1 when another part follows, else 0        |
//! | 0x8    | 4    | `part`: this file's decoded size (= the LZ header) |
//! | 0xC    | 4    | `total`: the whole object's decoded size           |
//! | 0x10   | n    | tag-`0x10` LZ stream                               |
//!
//! After the stream only zero bytes may follow (alignment to 4, or zero fill).
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{err, u32le, Result, MAX_OUTPUT};

/// The file magic.
pub const MAGIC: &[u8; 4] = b"PACK";
/// Header length.
pub const HEADER_LEN: usize = 16;

/// A parsed `PACK` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackFile {
    /// Another part follows.
    pub more: bool,
    /// This part's decoded size.
    pub part: u32,
    /// The whole object's decoded size.
    pub total: u32,
    /// The stored LZ stream.
    pub stream: Vec<u8>,
    /// Zero bytes after the stream.
    pub zero_tail: usize,
}

/// Whether `data` begins with the magic and a header-sized prefix.
pub fn is_pack(data: &[u8]) -> bool {
    data.len() > HEADER_LEN && data.starts_with(MAGIC)
}

impl PackFile {
    /// Strict parse: header, a complete LZ stream producing `part` bytes, `part <=
    /// total`, and only zeros after the stream.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !is_pack(data) {
            return err("PACK: bad magic or short file");
        }
        let more = u32le(data, 4).unwrap();
        let part = u32le(data, 8).unwrap();
        let total = u32le(data, 12).unwrap();
        if more > 1 {
            return err(format!("PACK: continuation flag {more}"));
        }
        if part > total || total as usize > MAX_OUTPUT {
            return err(format!("PACK: part {part} / total {total}"));
        }
        let body = &data[HEADER_LEN..];
        if body[0] != 0x10 {
            return err(format!("PACK: stream tag {:#04x}", body[0]));
        }
        let out = formatkit_codec::decode_tagged_lz77(body, part as usize)
            .map_err(|e| crate::CodecError(format!("PACK: {e}")))?;
        if out.bytes.len() != part as usize {
            return err(format!(
                "PACK: stream decodes to {} bytes, header says {part}",
                out.bytes.len()
            ));
        }
        let tail = &body[out.consumed..];
        if tail.iter().any(|&b| b != 0) {
            return err("PACK: data after the stream");
        }
        Ok(Self {
            more: more == 1,
            part,
            total,
            stream: body[..out.consumed].to_vec(),
            zero_tail: tail.len(),
        })
    }

    /// This part's decoded bytes.
    pub fn decode(&self) -> Result<Vec<u8>> {
        formatkit_codec::decode_tagged_lz77(&self.stream, self.part as usize)
            .map(|o| o.bytes)
            .map_err(|e| crate::CodecError(format!("PACK: {e}")))
    }

    /// The file bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(HEADER_LEN + self.stream.len() + self.zero_tail);
        v.extend_from_slice(MAGIC);
        v.extend_from_slice(&u32::from(self.more).to_le_bytes());
        v.extend_from_slice(&self.part.to_le_bytes());
        v.extend_from_slice(&self.total.to_le_bytes());
        v.extend_from_slice(&self.stream);
        v.resize(v.len() + self.zero_tail, 0);
        v
    }

    /// A single-part file holding `data` with the shipped encoder's stream: greedy
    /// longest match, distance at least 2, the farthest distance on ties
    /// (`nds_compress::lz`, rules `min2-far`), zero-padded to 4 bytes.
    pub fn encode(data: &[u8]) -> Result<Self> {
        let stream = nds_compress::lz::encode(data, SHIPPED_RULES)
            .map_err(|e| crate::CodecError(format!("PACK: {e}")))?;
        let zero_tail = (4 - stream.len() % 4) % 4;
        Ok(Self {
            more: false,
            part: data.len() as u32,
            total: data.len() as u32,
            stream,
            zero_tail,
        })
    }
}

/// The LZ match rules of the encoder that made the shipped streams.
pub const SHIPPED_RULES: nds_compress::lz::Rules = nds_compress::lz::Rules {
    min_distance: 2,
    tie: nds_compress::lz::Tie::Farthest,
};

/// Name of continuation part `k` (`k >= 2`) of the file called `first`.
pub fn part_name(first: &str, k: usize) -> String {
    format!("{first}.f{k}")
}

/// Join the parts of one object, in order: every part but the last must set `more`, all
/// must agree on `total`, and the parts' sizes must add up to it.
pub fn join(parts: &[PackFile]) -> Result<Vec<u8>> {
    let Some(first) = parts.first() else {
        return err("PACK: no parts");
    };
    let mut out = Vec::with_capacity(first.total as usize);
    for (k, p) in parts.iter().enumerate() {
        let last = k + 1 == parts.len();
        if p.more == last || p.total != first.total {
            return err(format!("PACK: part {k} does not chain"));
        }
        out.extend_from_slice(&p.decode()?);
    }
    if out.len() != first.total as usize {
        return err(format!(
            "PACK: parts give {} bytes, total is {}",
            out.len(),
            first.total
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn round_trip_and_join() {
        let data: Vec<u8> = (0..3000u32).map(|i| (i % 37) as u8).collect();
        let f = PackFile::encode(&data).unwrap();
        let b = f.to_bytes();
        let p = PackFile::parse(&b).unwrap();
        assert_eq!(p.to_bytes(), b);
        assert_eq!(join(&[p]).unwrap(), data);
        let mut a = PackFile::encode(&data[..1000]).unwrap();
        let mut c = PackFile::encode(&data[1000..]).unwrap();
        a.more = true;
        a.total = 3000;
        c.total = 3000;
        assert_eq!(join(&[a.clone(), c.clone()]).unwrap(), data);
        assert!(join(&[c, a]).is_err());
        let mut bad = b.clone();
        bad.push(1);
        assert!(PackFile::parse(&bad).is_err());
    }
}
