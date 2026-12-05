//! Block byte-pair encoding, as decoded by one engine's archive job runner for members
//! flagged `1` (see the indexed `ARCH` layout in `nds-engine-archive`).
//!
//! The stream is a sequence of blocks until the stored size is used up. Each block:
//!
//! 1. A pair table over codes `0..256`, initially every code standing for itself. A
//!    count byte `c`: above `0x7F` skips `c - 0x7F` codes and reads no entries (count
//!    0 then still reads one entry unless the skip reached 256); otherwise `c + 1`
//!    entries follow. An entry is a byte `left`; when `left` differs from the current
//!    code a `right` byte follows and the code expands to `left, right`. After the
//!    entries, unless code 256 is reached, the next count byte follows.
//! 2. A big-endian u16 count of packed bytes, then those bytes, each expanded
//!    recursively through the table (left first).
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{Result, MAX_OUTPUT};

/// Decode a whole block sequence.
pub fn decode(s: &[u8]) -> Result<Vec<u8>> {
    formatkit_codec::bpe::decode_bpe(s, MAX_OUTPUT)
        .map(|outcome| outcome.bytes)
        .map_err(|e| crate::CodecError(format!("BPE: {e}")))
}

/// Encode `data` as blocks of at most `block` input bytes, each with the identity
/// table (no pairs: skip 128 codes, code 128 as itself, skip the remaining 127), then
/// the literal bytes. Always
/// decodes back to `data`; it does not reproduce the shipped streams, which pair.
pub fn encode_stored(data: &[u8], block: usize) -> Vec<u8> {
    let block = block.clamp(1, 0xFFFF);
    formatkit_codec::bpe::encode_bpe_stored(data, block)
        .expect("block clamped to 1..=0xFFFF is always valid")
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn stored_round_trip_and_pairs() {
        let d: Vec<u8> = (0..20000u32).map(|i| (i * 13 % 256) as u8).collect();
        assert_eq!(decode(&encode_stored(&d, 5000)).unwrap(), d);
        // Code 0x80 = (0x41, 0x42): skip 128 codes (0xFF = 0x7F + 128), one entry, then
        // skip the remaining 127.
        let mut s = vec![0xFF, 0x41, 0x42, 0xFE];
        s.extend_from_slice(&[0, 3, 0x80, 0x43, 0x80]);
        assert_eq!(decode(&s).unwrap(), b"ABCAB");
    }
}
