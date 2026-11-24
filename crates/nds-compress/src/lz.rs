//! Tagged LZ77 (`0x10`) and extended LZ77 (`0x11`) encoding with explicit
//! match-selection rules, for reproducing an existing stream byte for byte.
//!
//! The stream format is `MICompressionHeader` + flag-grouped tokens (NitroSDK 3.0
//! `include/nitro/mi/uncompress.h`); [`crate::encode`] writes a valid stream, but
//! shipped streams were made by more than one encoder. Both rules below are
//! corpus-derived (our own analysis of shipped streams, no official description): every
//! encoder seen is greedy (it takes the longest match at each position, a literal when
//! none reaches 3 bytes), and they differ only in the smallest distance they use and in
//! which distance they keep when several give the same longest length. The `0x11` form
//! takes lengths 3..=16 in two bytes, 17..=272 in three and 273..=65808 in four, always
//! the shortest form for the length.

use formatkit_codec::write_tagged_header;

/// Which distance wins among matches of equal (longest) length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tie {
    /// The nearest (smallest distance).
    Nearest,
    /// The farthest (largest distance).
    Farthest,
}

/// Match-selection rules of one encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    /// Smallest copy distance used (1, or 2 for decoders that write 16-bit units).
    pub min_distance: usize,
    pub tie: Tie,
}

impl Rules {
    /// Every rule set seen in shipped streams, in the order [`crate::encode`]'s default
    /// comes first.
    pub const ALL: [Rules; 4] = [
        Rules {
            min_distance: 2,
            tie: Tie::Nearest,
        },
        Rules {
            min_distance: 2,
            tie: Tie::Farthest,
        },
        Rules {
            min_distance: 1,
            tie: Tie::Nearest,
        },
        Rules {
            min_distance: 1,
            tie: Tie::Farthest,
        },
    ];

    /// A short name for logs (`min2-near`, ...).
    pub fn name(self) -> String {
        format!(
            "min{}-{}",
            self.min_distance,
            match self.tie {
                Tie::Nearest => "near",
                Tie::Farthest => "far",
            }
        )
    }
}

const MIN_LEN: usize = 3;
const MAX_LEN: usize = 18;
const MAX_LEN_EXTENDED: usize = 0x10110;
const MAX_DIST: usize = 4096;
const HASH_BITS: u32 = 16;

fn hash3(d: &[u8], i: usize) -> usize {
    let v = (u32::from(d[i]) << 16) | (u32::from(d[i + 1]) << 8) | u32::from(d[i + 2]);
    (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
}

/// The greedy token stream: flag groups of literals and `(distance, length)` copies,
/// written by `emit`.
fn greedy(
    data: &[u8],
    rules: Rules,
    max_len: usize,
    out: &mut Vec<u8>,
    emit: impl Fn(&mut Vec<u8>, usize, usize),
) {
    let n = data.len();
    let min_dist = rules.min_distance.clamp(1, MAX_DIST);
    let mut head = vec![usize::MAX; 1 << HASH_BITS];
    let mut prev = vec![usize::MAX; n];
    let mut inserted = 0usize;
    let mut chain: Vec<usize> = Vec::with_capacity(MAX_DIST);
    let mut i = 0usize;
    while i < n {
        let flag_at = out.len();
        out.push(0);
        for bit in 0..8 {
            if i >= n {
                break;
            }
            while inserted < i {
                if inserted + MIN_LEN <= n {
                    let h = hash3(data, inserted);
                    prev[inserted] = head[h];
                    head[h] = inserted;
                }
                inserted += 1;
            }
            let limit = max_len.min(n - i);
            let (mut best_len, mut best_dist) = (0usize, 0usize);
            if limit >= MIN_LEN {
                // Candidates nearest first; scanned in preference order so the first
                // one reaching `limit` ends the search.
                chain.clear();
                let mut cand = head[hash3(data, i)];
                while cand != usize::MAX && i - cand <= MAX_DIST {
                    if i - cand >= min_dist {
                        chain.push(cand);
                    }
                    cand = prev[cand];
                }
                if rules.tie == Tie::Farthest {
                    chain.reverse();
                }
                for &c in &chain {
                    let mut l = 0;
                    while l < limit && data[c + l] == data[i + l] {
                        l += 1;
                    }
                    if l > best_len {
                        best_len = l;
                        best_dist = i - c;
                        if l == limit {
                            break;
                        }
                    }
                }
            }
            if best_len >= MIN_LEN {
                out[flag_at] |= 0x80 >> bit;
                emit(out, best_dist, best_len);
                i += best_len;
            } else {
                out.push(data[i]);
                i += 1;
            }
        }
    }
}

/// Encode `data` (1..=0xFF_FFFF bytes) as a tagged `0x10` stream under `rules`.
/// Exhaustive within the window: the result is exactly the greedy encoder's.
pub fn encode(data: &[u8], rules: Rules) -> formatkit_core::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 8 + 8);
    write_tagged_header(&mut out, 0x10, data.len())?;
    greedy(data, rules, MAX_LEN, &mut out, |out, d, l| {
        let (l, d) = (l - MIN_LEN, d - 1);
        out.push(((l << 4) | (d >> 8)) as u8);
        out.push(d as u8);
    });
    Ok(out)
}

/// Encode `data` as an extended tagged `0x11` stream under `rules` (a 4-byte header up
/// to 0xFF_FFFF bytes, else the 8-byte extended-size header).
pub fn encode_extended(data: &[u8], rules: Rules) -> formatkit_core::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 8 + 8);
    if data.len() <= 0xFF_FFFF {
        write_tagged_header(&mut out, 0x11, data.len())?;
    } else {
        formatkit_codec::write_tagged_header_extended(&mut out, 0x11, data.len())?;
    }
    greedy(data, rules, MAX_LEN_EXTENDED, &mut out, |out, d, l| {
        let d = d - 1;
        if l <= 16 {
            out.push((((l - 1) << 4) | (d >> 8)) as u8);
            out.push(d as u8);
        } else if l <= 0x110 {
            let l = l - 0x11;
            out.push((l >> 4) as u8);
            out.push((((l & 0xF) << 4) | (d >> 8)) as u8);
            out.push(d as u8);
        } else {
            let l = l - 0x111;
            out.push((0x10 | (l >> 12)) as u8);
            out.push((l >> 4) as u8);
            out.push((((l & 0xF) << 4) | (d >> 8)) as u8);
            out.push(d as u8);
        }
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use formatkit_codec::{
        decode_tagged_lz77, decode_tagged_lz77_extended, encode_tagged_lz77,
        encode_tagged_lz77_extended, encode_tagged_lz77_with_min_distance,
    };

    fn samples() -> Vec<Vec<u8>> {
        let mut x = 0x2545_F491u32;
        let noisy: Vec<u8> = (0..20000)
            .map(|i| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                if i % 7 == 0 {
                    (x >> 24) as u8
                } else {
                    (i / 40 % 5) as u8
                }
            })
            .collect();
        vec![
            b"abcabcabcabcabcabc-ndskit-ndskit-ndskit".repeat(50),
            vec![0u8; 9000],
            (0..30000u32).map(|i| (i * 7 % 13) as u8).collect(),
            noisy,
        ]
    }

    #[test]
    fn nearest_rules_match_the_reference_encoders() {
        for d in samples() {
            let near2 = Rules {
                min_distance: 2,
                tie: Tie::Nearest,
            };
            let near1 = Rules {
                min_distance: 1,
                tie: Tie::Nearest,
            };
            assert_eq!(
                encode(&d, near2).unwrap(),
                encode_tagged_lz77_with_min_distance(&d, 2).unwrap()
            );
            assert_eq!(encode(&d, near1).unwrap(), encode_tagged_lz77(&d).unwrap());
            assert_eq!(
                encode_extended(&d, near1).unwrap(),
                encode_tagged_lz77_extended(&d).unwrap()
            );
        }
    }

    #[test]
    fn every_rule_set_round_trips() {
        for d in samples() {
            for r in Rules::ALL {
                let e = encode(&d, r).unwrap();
                assert_eq!(
                    decode_tagged_lz77(&e, d.len()).unwrap().bytes,
                    d,
                    "{}",
                    r.name()
                );
                let e = encode_extended(&d, r).unwrap();
                assert_eq!(
                    decode_tagged_lz77_extended(&e, d.len()).unwrap().bytes,
                    d,
                    "{}",
                    r.name()
                );
            }
        }
    }
}
