//! `1OZL` files: a 12-byte header in front of one LZO1X-grammar stream.
//!
//! Layout (all little-endian), as read by the engine's resource loader, which checks
//! the first word against the magic and then passes `+0xC`, the stored length and the
//! destination to its stream decoder:
//!
//! | offset | size | field                               |
//! |--------|------|-------------------------------------|
//! | 0x0    | 4    | magic `"1OZL"`                      |
//! | 0x4    | 4    | decoded size (the allocation size)  |
//! | 0x8    | 4    | stream length                       |
//! | 0xC    | n    | stream; the file ends with it       |
//!
//! [`Lzo1File::encode`] reproduces the shipped streams byte for byte (see
//! [`nds_compress::lzo1x`] for the measured parse).
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{err, u32le, Result, MAX_OUTPUT};

/// The file magic.
pub const MAGIC: &[u8; 4] = b"1OZL";
/// Header length.
pub const HEADER_LEN: usize = 12;
/// Largest back-reference distance the grammar can express.
pub const MAX_DISTANCE: usize = 0xBFFF;

/// A parsed `1OZL` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lzo1File {
    /// Declared decoded size.
    pub decoded_size: u32,
    /// The stored stream (`decoded_size` bytes once decoded).
    pub stream: Vec<u8>,
}

/// Whether `data` begins with the magic.
pub fn is_lzo1(data: &[u8]) -> bool {
    data.starts_with(MAGIC)
}

impl Lzo1File {
    /// Strict parse: magic, a stream length that ends exactly at the end of the file.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !is_lzo1(data) {
            return err("1OZL: bad magic");
        }
        let decoded_size =
            u32le(data, 4).ok_or_else(|| crate::CodecError("1OZL: short header".into()))?;
        let len = u32le(data, 8).unwrap_or(0) as usize;
        if data.len() < HEADER_LEN || HEADER_LEN + len != data.len() {
            return err(format!(
                "1OZL: stream length {len} does not end the {}-byte file",
                data.len()
            ));
        }
        Ok(Self {
            decoded_size,
            stream: data[HEADER_LEN..].to_vec(),
        })
    }

    /// Decode the stream; it must produce exactly `decoded_size` bytes and end exactly
    /// at the end of the stored stream.
    pub fn decode(&self) -> Result<Vec<u8>> {
        if self.decoded_size as usize > MAX_OUTPUT {
            return err("1OZL: decoded size over limit");
        }
        let (out, used) = decode_stream(&self.stream, self.decoded_size as usize)?;
        if used != self.stream.len() {
            return err(format!(
                "1OZL: end marker at {used} of a {}-byte stream",
                self.stream.len()
            ));
        }
        if out.len() != self.decoded_size as usize {
            return err(format!(
                "1OZL: decoded {} bytes, header says {}",
                out.len(),
                self.decoded_size
            ));
        }
        Ok(out)
    }

    /// The file bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(HEADER_LEN + self.stream.len());
        v.extend_from_slice(MAGIC);
        v.extend_from_slice(&self.decoded_size.to_le_bytes());
        v.extend_from_slice(&(self.stream.len() as u32).to_le_bytes());
        v.extend_from_slice(&self.stream);
        v
    }

    /// Wrap `data` with [`encode_stream`].
    pub fn encode(data: &[u8]) -> Self {
        Self {
            decoded_size: data.len() as u32,
            stream: encode_stream(data),
        }
    }
}

/// Decode a whole `1OZL` file.
pub fn decode(data: &[u8]) -> Result<Vec<u8>> {
    Lzo1File::parse(data)?.decode()
}

/// Decode an LZO1X stream up to `limit` output bytes, returning `(bytes, consumed)`.
pub fn decode_stream(s: &[u8], limit: usize) -> Result<(Vec<u8>, usize)> {
    formatkit_codec::lzo1x::decode_lzo1x(s, limit)
        .map(|outcome| (outcome.bytes, outcome.consumed))
        .map_err(|e| crate::CodecError(format!("1OZL: {e}")))
}

/// Encode `data` as one stream with the shipped encoder's parse
/// ([`nds_compress::lzo1x`]): the shipped streams come back byte for byte.
pub fn encode_stream(data: &[u8]) -> Vec<u8> {
    nds_compress::lzo1x::encode(data)
}

/// Encode `data` into an LZO1X-1 (single-pass greedy) stream: smaller effort, not the
/// shipped parse.
pub fn encode_stream_lzo1x_1(data: &[u8]) -> Vec<u8> {
    formatkit_codec::lzo1x::encode_lzo1x_1(data).expect("LZO1X-1 encoding of a slice is infallible")
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    fn roundtrip(data: &[u8]) {
        let f = Lzo1File::encode(data);
        let bytes = f.to_bytes();
        let back = Lzo1File::parse(&bytes).unwrap();
        assert_eq!(back.decode().unwrap(), data);
    }

    #[test]
    fn encoder_round_trips() {
        roundtrip(b"");
        roundtrip(b"a");
        roundtrip(b"abc");
        roundtrip(b"abcabcabcabc");
        let mut v = Vec::new();
        for i in 0..70_000u32 {
            v.push((i % 251) as u8 ^ (i / 997) as u8);
        }
        roundtrip(&v);
        roundtrip(&vec![7u8; 5000]);
        let mut w: Vec<u8> = (0..300).map(|i| (i * 7) as u8).collect();
        w.extend_from_slice(&w.clone()[..40]);
        roundtrip(&w);
    }

    #[test]
    fn rejects_trailing_and_truncation() {
        let mut b = Lzo1File::encode(b"hello hello hello").to_bytes();
        b.push(0);
        assert!(Lzo1File::parse(&b).is_err());
        let f = Lzo1File {
            decoded_size: 17,
            stream: vec![0x20],
        };
        assert!(f.decode().is_err());
    }
}
