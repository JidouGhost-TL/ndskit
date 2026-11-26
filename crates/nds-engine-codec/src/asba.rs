//! `ASBASEFILE00` files: a 12-byte magic in front of one SDK tagged LZ stream.
//!
//! The engine's loader requires more than 11 bytes, compares the 12-character magic,
//! requires `(u32 at 0xC & 0xF0) == 0x10`, allocates `u32 at 0xC >> 8` bytes and runs
//! the hardware LZ decoder on `+0xC` (a non-zero low nibble selects the extended form);
//! the decoded file replaces the stored one. The stream runs to the end of the file.
//!
//! The shipped streams are the extended (`0x11`) form from a greedy encoder: longest
//! match, distance at least 2, the farthest distance on ties (`nds_compress::lz`
//! rules `min2-far`).
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{err, Result, MAX_OUTPUT};

pub const MAGIC: &[u8; 12] = b"ASBASEFILE00";

/// The LZ match rules of the encoder that made the shipped streams.
pub const SHIPPED_RULES: nds_compress::lz::Rules = nds_compress::lz::Rules {
    min_distance: 2,
    tie: nds_compress::lz::Tie::Farthest,
};

pub fn is_asba(data: &[u8]) -> bool {
    data.len() > 16 && data.starts_with(MAGIC) && data[12] & 0xF0 == 0x10
}

/// Decode a whole file: the stream must end exactly at the end of the file.
pub fn decode(data: &[u8]) -> Result<Vec<u8>> {
    if !is_asba(data) {
        return err("ASBA: bad magic or stream tag");
    }
    let s = &data[12..];
    let out = match s[0] {
        0x10 => formatkit_codec::decode_tagged_lz77(s, MAX_OUTPUT),
        0x11 => formatkit_codec::decode_tagged_lz77_extended(s, MAX_OUTPUT),
        t => return err(format!("ASBA: stream tag {t:#04x}")),
    }
    .map_err(|e| crate::CodecError(format!("ASBA: {e}")))?;
    if out.consumed != s.len() {
        return err(format!(
            "ASBA: stream ends at {} of {} bytes",
            out.consumed,
            s.len()
        ));
    }
    Ok(out.bytes)
}

/// Wrap `data` with the shipped encoder's extended-form stream.
pub fn encode(data: &[u8]) -> Result<Vec<u8>> {
    let s = nds_compress::lz::encode_extended(data, SHIPPED_RULES)
        .map_err(|e| crate::CodecError(format!("ASBA: {e}")))?;
    let mut v = MAGIC.to_vec();
    v.extend_from_slice(&s);
    Ok(v)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    #[test]
    fn round_trip() {
        let d: Vec<u8> = (0..4000u32).map(|i| (i % 91) as u8).collect();
        let b = super::encode(&d).unwrap();
        assert_eq!(super::decode(&b).unwrap(), d);
        let mut t = b.clone();
        t.push(0);
        assert!(super::decode(&t).is_err());
    }
}
