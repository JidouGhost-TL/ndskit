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
//! Stream grammar (from the game's decoder; `t` is the current token byte):
//!
//! - A first byte `t >= 0x12` is an initial run of `t - 0x11` literals; a run of 1..3
//!   is followed directly by a match token, a longer one by a token read as after a
//!   literal run.
//! - Literal run (`t < 0x10` where a run may start): `t + 3` literals; `t == 0` extends
//!   the count, each `0x00` byte adding 255, the first non-zero byte `b` giving
//!   `18 + 255·zeros + b`.
//! - After a literal run, `t < 0x10` is a 3-byte match at distance
//!   `0x801 + (t >> 2) + (next << 2)`.
//! - `t >= 0x40`: length `(t >> 5) + 1`, distance `1 + ((t >> 2) & 7) + (next << 3)`.
//! - `0x20..0x40`: length `(t & 31) + 2` (zero-extended from 31 like the literal run),
//!   distance `1 + (b0 >> 2) + (b1 << 6)`.
//! - `0x10..0x20`: length `(t & 7) + 2` (zero-extended from 7), distance
//!   `0x4000 + ((t & 8) << 11) + (b0 >> 2) + (b1 << 6)`; a distance part of zero is the
//!   end of the stream, which must be the end of the input.
//! - After a match with no trailing literals, `t < 0x10` starts a literal run; after
//!   1..3 trailing literals it is a 2-byte match at distance `1 + (t >> 2) + (next << 2)`.
//! - Each match's trailing literal count (0..3) sits in the low two bits of its
//!   token byte (`t >= 0x40`) or of its first distance byte (the other shapes).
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

struct In<'a> {
    s: &'a [u8],
    ip: usize,
}

impl In<'_> {
    fn byte(&mut self) -> Result<u8> {
        let b = *self
            .s
            .get(self.ip)
            .ok_or_else(|| crate::CodecError("1OZL: stream truncated".into()))?;
        self.ip += 1;
        Ok(b)
    }

    /// A zero-extended count: `base + 255·zeros + first non-zero byte`.
    fn extended(&mut self, base: usize) -> Result<usize> {
        let mut n = base;
        loop {
            let b = self.byte()?;
            if b != 0 {
                return Ok(n + b as usize);
            }
            n += 255;
            if n > MAX_OUTPUT {
                return err("1OZL: count over limit");
            }
        }
    }

    fn literals(&mut self, out: &mut Vec<u8>, n: usize, limit: usize) -> Result<()> {
        let src = self
            .s
            .get(self.ip..self.ip + n)
            .ok_or_else(|| crate::CodecError("1OZL: literals run past the stream".into()))?;
        if out.len() + n > limit {
            return err("1OZL: output past the declared size");
        }
        out.extend_from_slice(src);
        self.ip += n;
        Ok(())
    }
}

fn copy_match(out: &mut Vec<u8>, dist: usize, len: usize, limit: usize) -> Result<()> {
    use formatkit_codec::sliding_window::{append_match, MatchError};
    append_match(out, &[], dist, len, limit).map_err(|e| match e {
        MatchError::Distance => {
            crate::CodecError(format!("1OZL: distance {dist} before the output start"))
        }
        MatchError::OutputLimit => crate::CodecError("1OZL: output past the declared size".into()),
    })
}

#[derive(Clone, Copy)]
enum State {
    /// A token where a literal run may start.
    Top,
    /// A token right after a literal run.
    AfterRun,
    /// A match token right after 1..3 trailing literals.
    AfterTail,
}

/// Decode one stream, producing at most `limit` bytes. Returns the output and the
/// number of stream bytes consumed through the end marker.
#[allow(clippy::needless_late_init)] // one assignment per token shape reads clearer
pub fn decode_stream(s: &[u8], limit: usize) -> Result<(Vec<u8>, usize)> {
    let mut r = In { s, ip: 0 };
    let mut out = Vec::with_capacity(limit.min(MAX_OUTPUT));
    let mut state = State::Top;
    if let Some(&t) = s.first() {
        if t >= 0x12 {
            r.ip = 1;
            let n = (t - 0x11) as usize;
            r.literals(&mut out, n, limit)?;
            state = if n < 4 {
                State::AfterTail
            } else {
                State::AfterRun
            };
        }
    }
    loop {
        let t = r.byte()?;
        // `low` is the byte whose two low bits carry the trailing literal count.
        let low;
        match (state, t) {
            (State::Top, 0..=0x0F) => {
                let n = if t == 0 { r.extended(15)? } else { t as usize } + 3;
                r.literals(&mut out, n, limit)?;
                state = State::AfterRun;
                continue;
            }
            (State::AfterRun, 0..=0x0F) => {
                let b = r.byte()?;
                copy_match(
                    &mut out,
                    0x801 + (t as usize >> 2) + ((b as usize) << 2),
                    3,
                    limit,
                )?;
                low = t;
            }
            (State::AfterTail, 0..=0x0F) => {
                let b = r.byte()?;
                copy_match(
                    &mut out,
                    1 + (t as usize >> 2) + ((b as usize) << 2),
                    2,
                    limit,
                )?;
                low = t;
            }
            (_, 0x40..=0xFF) => {
                let b = r.byte()?;
                let dist = 1 + ((t as usize >> 2) & 7) + ((b as usize) << 3);
                copy_match(&mut out, dist, (t as usize >> 5) + 1, limit)?;
                low = t;
            }
            (_, 0x20..=0x3F) => {
                let len = match t & 31 {
                    0 => r.extended(31)?,
                    l => l as usize,
                } + 2;
                let (b0, b1) = (r.byte()?, r.byte()?);
                copy_match(
                    &mut out,
                    1 + (b0 as usize >> 2) + ((b1 as usize) << 6),
                    len,
                    limit,
                )?;
                low = b0;
            }
            (_, 0x10..=0x1F) => {
                let len = match t & 7 {
                    0 => r.extended(7)?,
                    l => l as usize,
                } + 2;
                let (b0, b1) = (r.byte()?, r.byte()?);
                let part = (((t & 8) as usize) << 11) + (b0 as usize >> 2) + ((b1 as usize) << 6);
                if part == 0 {
                    return Ok((out, r.ip));
                }
                copy_match(&mut out, 0x4000 + part, len, limit)?;
                low = b0;
            }
        }
        let tail = (low & 3) as usize;
        if tail == 0 {
            state = State::Top;
        } else {
            r.literals(&mut out, tail, limit)?;
            state = State::AfterTail;
        }
    }
}

fn push_extended(out: &mut Vec<u8>, mut n: usize) {
    while n > 255 {
        out.push(0);
        n -= 255;
    }
    out.push(n as u8);
}

/// Encode `data` as one stream: greedy longest match (nearest on ties) over the whole
/// window, minimum length 3, no 2-byte matches. Decodes back to `data`; the shipped
/// encoder makes different choices, so it is not byte-identical to shipped streams.
pub fn encode_stream(data: &[u8]) -> Vec<u8> {
    const HASH_BITS: u32 = 15;
    const MAX_CHAIN: usize = 4096;
    let n = data.len();
    let mut out = Vec::with_capacity(n / 2 + 16);
    let mut head = vec![usize::MAX; 1 << HASH_BITS];
    let mut prev = vec![usize::MAX; n];
    let hash = |p: usize| -> usize {
        let v = u32::from(data[p]) | u32::from(data[p + 1]) << 8 | u32::from(data[p + 2]) << 16;
        (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    };
    let insert = |p: usize, head: &mut Vec<usize>, prev: &mut Vec<usize>| {
        if p + 3 <= n {
            let h = hash(p);
            prev[p] = head[h];
            head[h] = p;
        }
    };
    // Index of the byte carrying the last match's trailing-literal bits.
    let mut low_at: Option<usize> = None;
    let mut lit_start = 0;
    let mut pos = 0;
    let flush = |out: &mut Vec<u8>, low_at: Option<usize>, lits: &[u8]| {
        let k = lits.len();
        if k == 0 {
            return;
        }
        if out.is_empty() && k <= 238 {
            out.push(k as u8 + 0x11);
        } else if let (Some(i), true) = (low_at, k <= 3) {
            out[i] |= k as u8;
        } else if k - 3 <= 15 {
            out.push((k - 3) as u8);
        } else {
            out.push(0);
            push_extended(out, k - 3 - 15);
        }
        out.extend_from_slice(lits);
    };
    while pos < n {
        let mut best = (0usize, 0usize);
        if pos + 3 <= n {
            let mut cand = head[hash(pos)];
            let mut steps = 0;
            while cand != usize::MAX && pos - cand <= MAX_DISTANCE && steps < MAX_CHAIN {
                let mut l = 0;
                while pos + l < n && data[cand + l] == data[pos + l] {
                    l += 1;
                }
                if l > best.0 {
                    best = (l, pos - cand);
                    if pos + l == n {
                        break;
                    }
                }
                cand = prev[cand];
                steps += 1;
            }
        }
        let (len, dist) = best;
        if len < 3 {
            insert(pos, &mut head, &mut prev);
            pos += 1;
            continue;
        }
        flush(&mut out, low_at, &data[lit_start..pos]);
        if len <= 8 && dist <= 2048 {
            let d = dist - 1;
            low_at = Some(out.len());
            out.push((((len - 1) << 5) | ((d & 7) << 2)) as u8);
            out.push((d >> 3) as u8);
        } else if dist <= 0x4000 {
            let d = dist - 1;
            let l = len - 2;
            if l <= 31 {
                out.push(0x20 | l as u8);
            } else {
                out.push(0x20);
                push_extended(&mut out, l - 31);
            }
            low_at = Some(out.len());
            out.push(((d & 63) << 2) as u8);
            out.push((d >> 6) as u8);
        } else {
            let d = dist - 0x4000;
            let l = len - 2;
            let hi = (((d >> 14) & 1) << 3) as u8;
            if l <= 7 {
                out.push(0x10 | hi | l as u8);
            } else {
                out.push(0x10 | hi);
                push_extended(&mut out, l - 7);
            }
            low_at = Some(out.len());
            out.push(((d & 63) << 2) as u8);
            out.push(((d >> 6) & 0xFF) as u8);
        }
        for p in pos..pos + len {
            insert(p, &mut head, &mut prev);
        }
        pos += len;
        lit_start = pos;
    }
    flush(&mut out, low_at, &data[lit_start..]);
    out.extend_from_slice(&[0x11, 0, 0]);
    out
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
