//! A clean-room reproduction of liblzo2's LZO1X-999 (level-9) encoder parse.
//!
//! This is the parse `nds_compress` maps its `1OZL` tag onto to re-encode the shipped
//! engine streams byte for byte; it carries no console or engine policy of its own (the
//! grammar is the one `formatkit_codec::lzo1x` decodes): literal runs, and matches in
//! five shapes: a 2-byte match after 1..=3 trailing literals (distance <= 0x400), a
//! 3-byte match right after a literal run of 4 or more (distance 0x801..=0xC00), a short
//! match (length 3..=8, distance <= 0x800), a mid match (distance <= 0x4000) and a far
//! match (distance 0x4001..=0xBFFF), then the `11 00 00` end marker.
//!
//! **Clean room.** Everything below was measured, not ported: the parse was inferred
//! from the shipped streams themselves (decoded with the game's own decoder grammar) and
//! from a reference compressor run strictly as a black box (chosen inputs in, bytes
//! out). No LZO implementation's source code was read. Provenance is recorded in the
//! research hub's decision log.
//!
//! The parse, as measured:
//!
//! - **Match finder.** Every position is indexed in one of 2^14 buckets by a hash of its
//!   first three bytes (the hash was recovered from black-box bucket collisions). A
//!   search walks the bucket nearest first, at most 4096 entries (entries of other keys
//!   count) and no further back than 0xBFFF; a candidate is kept only when it is longer
//!   than every nearer one, and lengths stop at 2048 (or the end of the input). A 2-byte
//!   match is the nearest earlier occurrence of the first two bytes.
//! - **Shortening.** The longest candidate `(L, D)` is replaced by the candidate of
//!   length exactly `L - 1` when `4 <= L <= 9`, `D > 0x800` and that candidate is within
//!   0x800; a far match of length 10 by the length-8 candidate within 0x800; a far match
//!   of length 10..=34 by the `L - 1` candidate within 0x4000.
//! - **Admissibility.** A 2-byte match needs 1..=3 literals since a previous match; a
//!   3-byte match that would cost three bytes is skipped after 4 or more literals (or
//!   before the first match).
//! - **Lookahead.** Scores are `2·length − 4·cost` (cost in bytes, so literals cost 4
//!   per byte in this unit: 4 for most literals, 8 for the 4th literal after a match,
//!   which ends the free 1..=3-literal tail, and 6 for the 19th, which needs a length
//!   byte). The match at `p` is deferred when the best match at `p + 1` (or, only if the
//!   match at `p` costs 3 bytes or more, at `p + 2`) is at least as long and its score,
//!   counting the literals skipped, is at least as high. A deferral past two positions
//!   skips both; it becomes a 2-byte match at the current distance when that is
//!   admissible.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;

const MAX_DISTANCE: usize = 0xBFFF;
const MAX_LEN: usize = 2048;
const CHAIN: usize = 4096;
const NONE: usize = usize::MAX;
const HASH_BITS: u32 = 14;

struct Finder<'a> {
    data: &'a [u8],
    /// Nearest earlier position with the same first three bytes.
    prev3: Vec<usize>,
    /// Nearest earlier position with the same first two bytes.
    prev2: Vec<usize>,
}

/// The bucket of the three bytes at `p`.
fn hash3(d: &[u8], p: usize) -> usize {
    let v = ((u32::from(d[p]) << 5 ^ u32::from(d[p + 1])) << 5) ^ u32::from(d[p + 2]);
    ((v.wrapping_mul(0x9F5F) >> 5) & ((1 << HASH_BITS) - 1)) as usize
}

impl<'a> Finder<'a> {
    fn new(data: &'a [u8]) -> Self {
        let n = data.len();
        let mut prev3 = vec![NONE; n];
        let mut prev2 = vec![NONE; n];
        let mut head2 = vec![NONE; 1 << 16];
        let mut head3 = vec![NONE; 1 << HASH_BITS];
        for p in 0..n {
            if p + 2 <= n {
                let k2 = (usize::from(data[p]) << 8) | usize::from(data[p + 1]);
                prev2[p] = head2[k2];
                head2[k2] = p;
            }
            if p + 3 <= n {
                let h = hash3(data, p);
                prev3[p] = head3[h];
                head3[h] = p;
            }
        }
        Self { data, prev3, prev2 }
    }

    /// Candidates at `p`: `(length, distance)` with strictly increasing lengths and
    /// distances, a leading 2-byte entry when the nearest 2-byte match is nearer than
    /// every longer one.
    /// Returns whether the walk stopped at the entry limit.
    fn candidates(&self, p: usize, out: &mut Vec<(usize, usize)>) -> bool {
        out.clear();
        let d = self.data;
        let n = d.len();
        if p + 2 > n {
            return false;
        }
        let lim = (n - p).min(MAX_LEN);
        let mut best = 1;
        let q2 = self.prev2[p];
        if q2 != NONE && p - q2 <= MAX_DISTANCE {
            out.push((2, p - q2));
            best = 2;
        }
        if p + 3 > n {
            return false;
        }
        let mut c = self.prev3[p];
        let mut steps = 0;
        while c != NONE && p - c <= MAX_DISTANCE && steps < CHAIN {
            let cu = c;
            if d[cu..cu + 3] != d[p..p + 3] {
                c = self.prev3[cu];
                steps += 1;
                continue;
            }
            let mut l = 3;
            while l < lim && d[cu + l] == d[p + l] {
                l += 1;
            }
            if l > best {
                let dist = p - cu;
                if best == 2 && out.len() == 1 && out[0].1 > dist {
                    out.clear();
                }
                out.push((l, dist));
                best = l;
                if l == lim {
                    return false;
                }
            }
            c = self.prev3[cu];
            steps += 1;
        }
        steps == CHAIN && c != NONE && p - c <= MAX_DISTANCE
    }
}

/// Literals since the previous match (or since the start).
#[derive(Clone, Copy)]
struct Lits {
    count: usize,
    after_match: bool,
}

impl Lits {
    fn plus(self, i: usize) -> Self {
        Self {
            count: self.count + i,
            after_match: self.after_match,
        }
    }
    /// A run of 4+ literals (or the stream start) precedes.
    fn long(self) -> bool {
        !self.after_match || self.count >= 4
    }
    /// One more literal, in half-bytes.
    fn next_cost(self) -> isize {
        match self.count {
            3 => 4,
            18 => 3,
            _ => 2,
        }
    }
}

fn ext_bytes(x: usize, lim: usize) -> usize {
    if x <= lim {
        0
    } else {
        1 + (x - lim - 1) / 255
    }
}

/// Bytes of a match token, or `None` when the shape is not admissible here.
fn match_cost(l: usize, d: usize, lits: Lits) -> Option<usize> {
    if l == 2 {
        return (lits.after_match && (1..=3).contains(&lits.count) && d <= 0x400).then_some(2);
    }
    if l == 3 && lits.long() && d > 0x800 && d <= 0xC00 {
        return Some(2);
    }
    if l <= 8 && d <= 0x800 {
        return Some(2);
    }
    if d <= 0x4000 {
        Some(3 + ext_bytes(l - 2, 31))
    } else {
        Some(3 + ext_bytes(l - 2, 7))
    }
}

struct Choice {
    len: usize,
    dist: usize,
    cost: usize,
    /// The shortening applied, as a [`Trace`] bit (0 for none).
    cut: u32,
}

fn exact(c: &[(usize, usize)], len: usize) -> Option<usize> {
    c.iter().find(|x| x.0 == len).map(|x| x.1)
}

/// The match taken at a position with candidates `c`, if any.
fn best(c: &[(usize, usize)], lits: Lits) -> Option<Choice> {
    let &(mut l, mut d) = c.last()?;
    let mut cut = 0;
    if (4..=9).contains(&l) && d > 0x800 {
        if let Some(d1) = exact(c, l - 1).filter(|&x| x <= 0x800) {
            l -= 1;
            d = d1;
            cut = Trace::CUT_TO_SHORT;
        }
    } else if l == 10 && d > 0x4000 && exact(c, 8).is_some_and(|x| x <= 0x800) {
        d = exact(c, 8).unwrap_or(d);
        l = 8;
        cut = Trace::CUT_FAR_TO_SHORT;
    } else if (10..=34).contains(&l) && d > 0x4000 {
        if let Some(d1) = exact(c, l - 1).filter(|&x| x <= 0x4000) {
            l -= 1;
            d = d1;
            cut = Trace::CUT_FAR_TO_MID;
        }
    }
    let cost = match_cost(l, d, lits)?;
    if l == 3 && cost == 3 && lits.long() {
        return None;
    }
    Some(Choice {
        len: l,
        dist: d,
        cost,
        cut,
    })
}

fn score(len: usize, cost: usize) -> isize {
    2 * len as isize - 4 * cost as isize
}

fn push_ext(o: &mut Vec<u8>, mut n: usize) {
    while n > 255 {
        o.push(0);
        n -= 255;
    }
    o.push(n as u8);
}

/// Stream writer: literal runs and the four match shapes.
struct Writer {
    out: Vec<u8>,
    /// Index of the byte whose low two bits take the next 1..=3 trailing literals.
    low: Option<usize>,
    /// 0: a literal run may start; 1: after a run of 4+; 2: after 1..=3 trailing literals.
    state: u8,
    first: bool,
}

impl Writer {
    fn literals(&mut self, lits: &[u8]) {
        let k = lits.len();
        if k == 0 {
            if !self.first {
                self.state = 0;
            }
            return;
        }
        if self.first && k <= 238 {
            self.out.push((k + 0x11) as u8);
            self.state = if k < 4 { 2 } else { 1 };
        } else if let (Some(i), true) = (self.low, k <= 3) {
            self.out[i] |= k as u8;
            self.state = 2;
        } else if k <= 18 {
            self.out.push((k - 3) as u8);
            self.state = 1;
        } else {
            self.out.push(0);
            push_ext(&mut self.out, k - 18);
            self.state = 1;
        }
        self.out.extend_from_slice(lits);
        self.first = false;
    }

    /// Write one match; returns its shape as a [`Trace`] bit.
    fn matched(&mut self, l: usize, d: usize) -> u32 {
        self.first = false;
        let o = &mut self.out;
        let shape;
        if l == 2 {
            shape = Trace::SHAPE_PAIR;
            let d = d - 1;
            self.low = Some(o.len());
            o.push(((d & 3) << 2) as u8);
            o.push((d >> 2) as u8);
        } else if l == 3 && self.state == 1 && d > 0x800 && d <= 0xC00 {
            shape = Trace::SHAPE_AFTER_RUN;
            let d = d - 0x801;
            self.low = Some(o.len());
            o.push(((d & 3) << 2) as u8);
            o.push((d >> 2) as u8);
        } else if l <= 8 && d <= 0x800 {
            shape = Trace::SHAPE_SHORT;
            let d = d - 1;
            self.low = Some(o.len());
            o.push((((l - 1) << 5) | ((d & 7) << 2)) as u8);
            o.push((d >> 3) as u8);
        } else if d <= 0x4000 {
            shape = Trace::SHAPE_MID;
            let d = d - 1;
            let x = l - 2;
            if x <= 31 {
                o.push(0x20 | x as u8);
            } else {
                o.push(0x20);
                push_ext(o, x - 31);
            }
            self.low = Some(o.len());
            o.push(((d & 63) << 2) as u8);
            o.push((d >> 6) as u8);
        } else {
            shape = Trace::SHAPE_FAR;
            let d = d - 0x4000;
            let x = l - 2;
            let hi = (((d >> 14) & 1) << 3) as u8;
            if x <= 7 {
                o.push(0x10 | hi | x as u8);
            } else {
                o.push(0x10 | hi);
                push_ext(o, x - 7);
            }
            self.low = Some(o.len());
            o.push(((d & 63) << 2) as u8);
            o.push(((d >> 6) & 0xFF) as u8);
        }
        self.state = 0;
        shape
    }
}

/// Cached candidates: position, list, and whether the walk hit its entry limit.
type Slot = (usize, Vec<(usize, usize)>, bool);

/// Which parse rules and stream shapes one encoding used (for corpus coverage).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Trace(pub u32);

impl Trace {
    /// A match deferred by one literal for a better one at the next position.
    pub const DEFER_ONE: u32 = 1 << 0;
    /// A match deferred past two positions.
    pub const DEFER_TWO: u32 = 1 << 1;
    /// A two-position deferral written as a 2-byte match.
    pub const DEFER_TWO_AS_PAIR: u32 = 1 << 2;
    /// A taken match cut by one byte to fit the short shape.
    pub const CUT_TO_SHORT: u32 = 1 << 3;
    /// A taken far match of length 10 cut to a short-shape length 8.
    pub const CUT_FAR_TO_SHORT: u32 = 1 << 4;
    /// A taken far match cut by one byte to fit the mid shape.
    pub const CUT_FAR_TO_MID: u32 = 1 << 5;
    /// A search at a taken position stopped at the 4096-entry limit.
    pub const CHAIN_LIMIT: u32 = 1 << 6;
    /// A deferral weighed the 4th literal after a match (tail becomes a run).
    pub const COST_RUN_START: u32 = 1 << 7;
    /// A deferral weighed the 19th literal of a run (length byte).
    pub const COST_RUN_LENGTH: u32 = 1 << 8;
    /// A match of the maximum length, 2048.
    pub const MAX_LENGTH: u32 = 1 << 9;
    /// Shapes written: 2-byte, 3-byte after a run, short, mid, far.
    pub const SHAPE_PAIR: u32 = 1 << 10;
    pub const SHAPE_AFTER_RUN: u32 = 1 << 11;
    pub const SHAPE_SHORT: u32 = 1 << 12;
    pub const SHAPE_MID: u32 = 1 << 13;
    pub const SHAPE_FAR: u32 = 1 << 14;
    /// A literal run of 19 or more after the start (length byte).
    pub const LONG_RUN: u32 = 1 << 15;

    const NAMES: [&'static str; 16] = [
        "defer-one",
        "defer-two",
        "defer-two-as-pair",
        "cut-to-short",
        "cut-far-to-short",
        "cut-far-to-mid",
        "chain-limit",
        "cost-run-start",
        "cost-run-length",
        "max-length",
        "shape-pair",
        "shape-after-run",
        "shape-short",
        "shape-mid",
        "shape-far",
        "long-run",
    ];

    /// Names of the rules and shapes used.
    pub fn names(self) -> impl Iterator<Item = &'static str> {
        (0..Self::NAMES.len())
            .filter(move |b| self.0 & (1 << b) != 0)
            .map(|b| Self::NAMES[b])
    }
}

/// Encode `data` as one LZO1X-grammar stream, end marker included, with liblzo2's
/// LZO1X-999 (level-9) parse. The stream decodes back to `data`.
pub fn encode_lzo1x_999(data: &[u8]) -> Vec<u8> {
    encode_lzo1x_999_traced(data).0
}

/// [`encode_lzo1x_999`], also reporting which parse rules and shapes it used.
pub fn encode_lzo1x_999_traced(data: &[u8]) -> (Vec<u8>, Trace) {
    let n = data.len();
    let mut t = 0u32;
    let mut w = Writer {
        out: Vec::with_capacity(n / 2 + 16),
        low: None,
        state: 0,
        first: true,
    };
    let f = Finder::new(data);
    // Candidates for p, p + 1, p + 2 (with the walk's limit flag), cached by position.
    let mut cache: [Slot; 3] = [
        (usize::MAX, Vec::new(), false),
        (usize::MAX, Vec::new(), false),
        (usize::MAX, Vec::new(), false),
    ];
    let get = |p: usize, cache: &mut [Slot; 3]| -> usize {
        let slot = p % 3;
        if cache[slot].0 != p {
            cache[slot].0 = p;
            let mut v = core::mem::take(&mut cache[slot].1);
            cache[slot].2 = f.candidates(p, &mut v);
            cache[slot].1 = v;
        }
        slot
    };
    let mut lit_start = 0;
    let mut lits = Lits {
        count: 1,
        after_match: false,
    };
    let mut p = 1;
    while p < n {
        let s0 = get(p, &mut cache);
        let Some(a) = best(&cache[s0].1, lits) else {
            p += 1;
            lits = lits.plus(1);
            continue;
        };
        let limited = cache[s0].2;
        let sa = score(a.len, a.cost);
        let mut take = (a.len, a.dist);
        let mut lc = 0isize;
        for i in 1..=2usize {
            if i == 2 && a.cost < 3 {
                break;
            }
            let c = lits.plus(i - 1).next_cost();
            lc += c;
            if p + i >= n {
                break;
            }
            let si = get(p + i, &mut cache);
            if let Some(b) = best(&cache[si].1, lits.plus(i)) {
                let sb = score(i + b.len, b.cost) - 2 * lc;
                if b.len >= a.len && sb >= sa {
                    let tail = lits.after_match && (1..=3).contains(&lits.count);
                    take = if i == 2 && tail && a.dist <= 0x400 {
                        t |= Trace::DEFER_TWO_AS_PAIR;
                        (2, a.dist)
                    } else {
                        (0, i)
                    };
                    t |= if i == 1 {
                        Trace::DEFER_ONE
                    } else {
                        Trace::DEFER_TWO
                    };
                    for j in 0..i {
                        t |= match lits.plus(j).next_cost() {
                            4 => Trace::COST_RUN_START,
                            3 => Trace::COST_RUN_LENGTH,
                            _ => 0,
                        };
                    }
                    break;
                }
            }
        }
        if take.0 == 0 {
            // A deferral skips every position it looked past.
            let skip = take.1;
            p += skip;
            lits = lits.plus(skip);
            continue;
        }
        if take.0 == a.len {
            t |= a.cut;
            if limited {
                t |= Trace::CHAIN_LIMIT;
            }
            if a.len == MAX_LEN {
                t |= Trace::MAX_LENGTH;
            }
        }
        if p - lit_start >= 19 && lit_start > 0 {
            t |= Trace::LONG_RUN;
        }
        w.literals(&data[lit_start..p]);
        t |= w.matched(take.0, take.1);
        p += take.0;
        lit_start = p;
        lits = Lits {
            count: 0,
            after_match: true,
        };
    }
    if n - lit_start >= 19 && lit_start > 0 {
        t |= Trace::LONG_RUN;
    }
    w.literals(&data[lit_start..n]);
    w.out.extend_from_slice(&[0x11, 0, 0]);
    (w.out, Trace(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(s: &[u8], n: usize) -> Vec<u8> {
        let o = formatkit_codec::lzo1x::decode_lzo1x(s, n).expect("decodes");
        assert_eq!(o.consumed, s.len());
        o.bytes
    }

    fn sample(n: usize, seed: u32) -> Vec<u8> {
        // A deterministic mix of literals and back-references at every distance class.
        let mut x = seed;
        let mut rnd = move || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        };
        let mut v: Vec<u8> = Vec::with_capacity(n);
        while v.len() < n {
            let r = rnd();
            if v.len() > 4 && r % 3 != 0 {
                let dist = 1 + (rnd() as usize) % v.len().min(0xC000);
                let len = 2 + (rnd() as usize) % [6, 40, 400, 3000][(r as usize >> 8) % 4];
                for _ in 0..len {
                    v.push(v[v.len() - dist]);
                }
            } else {
                for _ in 0..1 + (r as usize >> 4) % 30 {
                    v.push(rnd() as u8 & [0x03, 0x0F, 0xFF][(r as usize >> 12) % 3]);
                }
            }
        }
        v.truncate(n);
        v
    }

    #[test]
    fn empty_input_is_the_end_marker() {
        assert_eq!(encode_lzo1x_999(&[]), [0x11, 0, 0]);
        assert_eq!(encode_lzo1x_999(&[7]), [0x12, 7, 0x11, 0, 0]);
    }

    #[test]
    fn streams_decode_back() {
        for (i, n) in [3usize, 18, 19, 239, 2049, 20_000, 70_000, 200_000]
            .into_iter()
            .enumerate()
        {
            let d = sample(n, 0x9E37_79B9 ^ i as u32);
            assert_eq!(decode(&encode_lzo1x_999(&d), n), d, "length {n}");
        }
        let zeros = vec![0u8; 100_000];
        assert_eq!(decode(&encode_lzo1x_999(&zeros), zeros.len()), zeros);
    }

    #[test]
    fn long_runs_use_maximal_matches() {
        // A run of one byte: one literal, then matches at distance 1 capped at 2048 bytes.
        let d = vec![0x5Au8; 5000];
        let s = encode_lzo1x_999(&d);
        assert_eq!(decode(&s, d.len()), d);
        assert!(s.len() < 40, "{} bytes", s.len());
    }
}
