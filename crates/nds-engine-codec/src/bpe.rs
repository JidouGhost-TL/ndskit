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

use crate::{err, Result, MAX_OUTPUT};

/// Decode a whole block sequence.
pub fn decode(s: &[u8]) -> Result<Vec<u8>> {
    let mut ip = 0usize;
    let mut out = Vec::new();
    let get = |ip: &mut usize| -> Result<u8> {
        let b = *s
            .get(*ip)
            .ok_or_else(|| crate::CodecError("BPE: stream truncated".into()))?;
        *ip += 1;
        Ok(b)
    };
    while ip < s.len() {
        let mut left = [0u8; 256];
        let mut right = [0u8; 256];
        for (k, l) in left.iter_mut().enumerate() {
            *l = k as u8;
        }
        let mut c = 0usize;
        let mut count = get(&mut ip)? as usize;
        loop {
            if count > 0x7F {
                c += count - 0x7F;
                count = 0;
            }
            if c > 256 {
                return err("BPE: pair table past code 255");
            }
            if c == 256 {
                break;
            }
            for _ in 0..=count {
                if c >= 256 {
                    return err("BPE: pair table past code 255");
                }
                let b = get(&mut ip)?;
                left[c] = b;
                if b as usize != c {
                    right[c] = get(&mut ip)?;
                }
                c += 1;
            }
            if c == 256 {
                break;
            }
            count = get(&mut ip)? as usize;
        }
        let hi = get(&mut ip)? as usize;
        let lo = get(&mut ip)? as usize;
        let mut size = hi << 8 | lo;
        let mut stack: Vec<u8> = Vec::new();
        loop {
            let x = if let Some(x) = stack.pop() {
                x
            } else {
                if size == 0 {
                    break;
                }
                size -= 1;
                get(&mut ip)?
            };
            if left[x as usize] == x {
                out.push(x);
                if out.len() > MAX_OUTPUT {
                    return err("BPE: output over limit");
                }
            } else {
                if stack.len() > 4096 {
                    return err("BPE: pair table loops");
                }
                stack.push(right[x as usize]);
                stack.push(left[x as usize]);
            }
        }
    }
    Ok(out)
}

/// Encode `data` as blocks of at most `block` input bytes, each with the identity
/// table (no pairs: skip 128 codes, code 128 as itself, skip the remaining 127), then
/// the literal bytes. Always
/// decodes back to `data`; it does not reproduce the shipped streams, which pair.
pub fn encode_stored(data: &[u8], block: usize) -> Vec<u8> {
    let block = block.clamp(1, 0xFFFF);
    let mut out = Vec::with_capacity(data.len() + data.len() / block * 4 + 4);
    for chunk in data.chunks(block) {
        out.extend_from_slice(&[0xFF, 0x80, 0xFE]);
        out.extend_from_slice(&(chunk.len() as u16).to_be_bytes());
        out.extend_from_slice(chunk);
    }
    out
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
