//! `"LZ77"`-prefixed containers around tagged LZ77 (`0x10`) streams (corpus-derived; no
//! official documentation covers them).
//!
//! Two shapes occur behind the same 4-byte ASCII prefix `LZ77`:
//!
//! - [`Wrapper::Plain`]: the prefix, then one complete tagged `0x10` stream.
//! - [`Wrapper::Chunked`] (every compressed message resource of one retail title): the
//!   prefix, a u32 whose low byte is `0xF7` and whose upper 24 bits are the decoded size, then one little-endian u16 per 0x1000-byte block of
//!   decoded output giving the *cumulative* end of that block's compressed stream
//!   relative to the end of the u16 table, then the blocks: each a complete tagged
//!   `0x10` stream decoding to 0x1000 bytes (the last one to the remainder). Derived
//!   from the 1,790 English message files of one retail title: every file decodes to
//!   exactly the declared size and the last cumulative end equals the stored length.
#[allow(unused_imports)]
use crate::prelude::*;
use formatkit_codec::{decode_tagged_lz77, encode_tagged_lz77_with_min_distance};
use formatkit_core::{Error, Result};

/// The ASCII prefix shared by both shapes.
pub const PREFIX: &[u8; 4] = b"LZ77";
/// Type byte of the chunked shape.
pub const CHUNKED_TAG: u8 = 0xF7;
/// Decoded bytes per chunk.
pub const CHUNK: usize = 0x1000;

/// Which `LZ77` shape a stream uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrapper {
    Plain,
    Chunked,
}

impl Wrapper {
    pub fn name(self) -> &'static str {
        match self {
            Self::Plain => "LZ77+lz10",
            Self::Chunked => "LZ77-chunked+lz10",
        }
    }
}

fn u16_at(d: &[u8], o: usize) -> Result<usize> {
    d.get(o..o + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]) as usize)
        .ok_or(Error::Truncated {
            offset: o,
            needed: 2,
            available: d.len().saturating_sub(o),
        })
}

/// Recognize the shape without decoding.
pub fn detect(data: &[u8]) -> Option<Wrapper> {
    if data.len() < 9 || &data[..4] != PREFIX {
        return None;
    }
    match data[4] {
        0x10 => Some(Wrapper::Plain),
        CHUNKED_TAG => Some(Wrapper::Chunked),
        _ => None,
    }
}

/// Decode either shape; the result must have exactly the declared size.
pub fn decode(data: &[u8], max_output: usize) -> Result<(Wrapper, Vec<u8>)> {
    let shape =
        detect(data).ok_or_else(|| Error::Malformed("not an LZ77-prefixed stream".into()))?;
    match shape {
        Wrapper::Plain => {
            let out = decode_tagged_lz77(&data[4..], max_output)?;
            Ok((shape, out.bytes))
        }
        Wrapper::Chunked => {
            let size = (u32::from_le_bytes([data[4], data[5], data[6], data[7]]) >> 8) as usize;
            if size > max_output {
                return Err(Error::InvalidField {
                    what: "LZ77 chunked size above the output limit",
                    value: size as u64,
                });
            }
            let chunks = size.div_ceil(CHUNK);
            let base = 8 + 2 * chunks;
            let mut out = Vec::with_capacity(size);
            let mut start = 0usize;
            for i in 0..chunks {
                let end = u16_at(data, 8 + 2 * i)?;
                let stream = data
                    .get(base + start..base + end)
                    .filter(|_| end >= start)
                    .ok_or_else(|| {
                        Error::Malformed(format!("LZ77 chunk {i} end {end:#x} out of range"))
                    })?;
                let want = (size - out.len()).min(CHUNK);
                let dec = decode_tagged_lz77(stream, CHUNK)?;
                if dec.bytes.len() != want {
                    return Err(Error::Malformed(format!(
                        "LZ77 chunk {i} decodes to {} bytes, expected {want}",
                        dec.bytes.len()
                    )));
                }
                out.extend_from_slice(&dec.bytes);
                start = end;
            }
            if base + start != data.len() {
                return Err(Error::Malformed(format!(
                    "LZ77 chunked stream ends at {:#x}, file is {:#x} bytes",
                    base + start,
                    data.len()
                )));
            }
            Ok((shape, out))
        }
    }
}

/// Encode `data` in the given shape. Back-references keep a distance of at least 2 so
/// the streams are also safe for 16-bit-unit decoders.
pub fn encode(shape: Wrapper, data: &[u8]) -> Result<Vec<u8>> {
    let mut out = PREFIX.to_vec();
    match shape {
        Wrapper::Plain => out.extend(encode_tagged_lz77_with_min_distance(data, 2)?),
        Wrapper::Chunked => {
            if data.is_empty() || data.len() > 0xFF_FFFF {
                return Err(Error::InvalidField {
                    what: "LZ77 chunked size",
                    value: data.len() as u64,
                });
            }
            out.extend_from_slice(
                &((data.len() as u32) << 8 | u32::from(CHUNKED_TAG)).to_le_bytes(),
            );
            let mut ends = Vec::new();
            let mut body = Vec::new();
            for chunk in data.chunks(CHUNK) {
                body.extend(encode_tagged_lz77_with_min_distance(chunk, 2)?);
                let end = u16::try_from(body.len()).map_err(|_| Error::InvalidField {
                    what: "LZ77 chunked compressed size (u16 cumulative ends)",
                    value: body.len() as u64,
                })?;
                ends.push(end);
            }
            for e in ends {
                out.extend_from_slice(&e.to_le_bytes());
            }
            out.extend(body);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::prelude::*;

    fn sample(n: usize) -> Vec<u8> {
        (0..n)
            .map(|i| (i * 7 % 23) as u8 ^ (i / 300) as u8)
            .collect()
    }

    #[test]
    fn chunked_round_trip_multi_block() {
        let data = sample(0x2A80);
        let enc = encode(Wrapper::Chunked, &data).unwrap();
        assert_eq!(detect(&enc), Some(Wrapper::Chunked));
        let (shape, dec) = decode(&enc, 1 << 20).unwrap();
        assert_eq!(shape, Wrapper::Chunked);
        assert_eq!(dec, data);
        // three cumulative ends, the last one reaching the end of the file
        let last = u16::from_le_bytes([enc[12], enc[13]]) as usize;
        assert_eq!(8 + 6 + last, enc.len());
    }

    #[test]
    fn plain_round_trip() {
        let data = sample(5000);
        let enc = encode(Wrapper::Plain, &data).unwrap();
        assert_eq!(decode(&enc, 1 << 20).unwrap(), (Wrapper::Plain, data));
    }

    #[test]
    fn rejects_bad_chunk_table() {
        let mut enc = encode(Wrapper::Chunked, &sample(0x1800)).unwrap();
        enc[8] = 0xFF;
        enc[9] = 0xFF;
        assert!(decode(&enc, 1 << 20).is_err());
        assert!(decode(b"LZ77\xF7", 1 << 20).is_err());
    }
}
