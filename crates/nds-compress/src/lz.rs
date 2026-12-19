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
#[allow(unused_imports)]
use crate::prelude::*;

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
    literal_tail: bool,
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
            // `literal_tail`: no search once only the minimum match length is left.
            if limit >= MIN_LEN && !(literal_tail && n - i == MIN_LEN) {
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
    greedy(data, rules, false, MAX_LEN, &mut out, emit_compact);
    Ok(out)
}

fn emit_compact(out: &mut Vec<u8>, d: usize, l: usize) {
    let (l, d) = (l - MIN_LEN, d - 1);
    out.push(((l << 4) | (d >> 8)) as u8);
    out.push(d as u8);
}

/// [`encode`] for the encoders that stop searching when exactly three bytes of input
/// are left and write them as literals, even where they repeat earlier bytes
/// (corpus-derived, like the rules: such a stream is greedy everywhere else, and a
/// match that starts earlier still runs to the last byte).
pub fn encode_literal_tail(data: &[u8], rules: Rules) -> formatkit_core::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 8 + 8);
    write_tagged_header(&mut out, 0x10, data.len())?;
    greedy(data, rules, true, MAX_LEN, &mut out, emit_compact);
    Ok(out)
}

/// The rule sets seen with the literal tail of [`encode_literal_tail`].
pub const LITERAL_TAIL_RULES: [Rules; 1] = [Rules {
    min_distance: 2,
    tie: Tie::Farthest,
}];

/// Log name of a literal-tail policy (`min2-far-tail3`).
pub fn literal_tail_name(rules: Rules) -> String {
    format!("{}-tail3", rules.name())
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
    greedy(
        data,
        rules,
        false,
        MAX_LEN_EXTENDED,
        &mut out,
        |out, d, l| {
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
        },
    );
    Ok(out)
}

/// The ring-buffer binary-tree match finder another family of shipped `0x10` encoders
/// uses (corpus-derived: our own analysis of shipped streams that no greedy rule set
/// reproduces).
///
/// The encoder keeps a 4096-byte ring holding the 18-byte lookahead and the 4078 bytes
/// before it, so no copy reaches farther than 4078 bytes. Every position is inserted
/// into a binary search tree keyed by its 18 bytes (one tree per first byte), and the
/// match is the one found while inserting: walking from the root, each node's common
/// prefix with the new key is measured, the longest wins and a later node only
/// replaces it when strictly longer (so ties go to the node met first on the path, not
/// to the nearest or farthest position); a node with all 18 bytes equal is replaced by
/// the new position. A position that slides out of the window is deleted from its
/// tree. The match is then cut to the bytes left in the input; at least 3 bytes make a
/// copy. Near the end the comparisons run into the ring past the input, which still
/// holds the bytes 4096 positions back, or `fill` before any were written there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeRules {
    /// The ring's initial contents: `Some(byte)`, or `None` for history that matches
    /// nothing.
    pub fill: Option<u8>,
    /// Smallest copy distance written: a match the tree finds nearer than this is
    /// written as a literal instead (1 for no limit). One family of shipped streams
    /// (corpus-derived) never copies from 1 byte back this way, so a run of one byte
    /// value goes out as literals until fewer than the lookahead's 18 bytes of it are
    /// left and an older run position matches them from 2 back.
    pub min_distance: usize,
}

impl TreeRules {
    /// Every variant seen in shipped streams, most common first.
    pub const ALL: [TreeRules; 4] = [
        TreeRules {
            fill: Some(0),
            min_distance: 1,
        },
        TreeRules {
            fill: Some(0x20),
            min_distance: 1,
        },
        TreeRules {
            fill: None,
            min_distance: 1,
        },
        TreeRules {
            fill: Some(0x20),
            min_distance: 2,
        },
    ];

    /// A short name for logs (`tree-fill00`, `tree-nofill`, `tree-fill20-min2`).
    pub fn name(self) -> String {
        let base = match self.fill {
            Some(b) => format!("tree-fill{b:02x}"),
            None => "tree-nofill".into(),
        };
        if self.min_distance > 1 {
            format!("{base}-min{}", self.min_distance)
        } else {
            base
        }
    }
}

/// The tree match finder of [`TreeRules`], over absolute positions.
struct Tree<'a> {
    data: &'a [u8],
    fill: Option<u8>,
    /// Per position: parent, left and right child (`NIL` when absent).
    dad: Vec<usize>,
    lson: Vec<usize>,
    rson: Vec<usize>,
    /// Per first byte: the tree's root.
    root: [usize; 256],
}

const NIL: usize = usize::MAX;
const RING: usize = 4096;
const LOOKAHEAD: usize = MAX_LEN;
/// Farthest copy: the ring less the lookahead.
const TREE_MAX_DIST: usize = RING - LOOKAHEAD;

impl<'a> Tree<'a> {
    fn new(data: &'a [u8], fill: Option<u8>) -> Self {
        let n = data.len();
        Self {
            data,
            fill,
            dad: vec![NIL; n],
            lson: vec![NIL; n],
            rson: vec![NIL; n],
            root: [NIL; 256],
        }
    }

    /// The ring's byte for position `q` (`None` never compares equal).
    fn at(&self, q: usize) -> Option<u8> {
        match self.data.get(q) {
            Some(&b) => Some(b),
            None if q >= RING => Some(self.data[q - RING]),
            None => self.fill,
        }
    }

    /// Insert position `r`; returns the longest match met on the way as
    /// `(length, position)`.
    fn insert(&mut self, r: usize) -> (usize, usize) {
        let key = usize::from(self.data[r]);
        let (mut best_len, mut best_pos) = (0, 0);
        let mut p = self.root[key];
        if p == NIL {
            self.root[key] = r;
            return (0, 0);
        }
        loop {
            let mut i = 1;
            let mut greater = true;
            while i < LOOKAHEAD {
                let (a, b) = (self.at(r + i), self.at(p + i));
                if a != b {
                    // `None` (history that matches nothing) sorts below every byte.
                    greater = a > b;
                    break;
                }
                i += 1;
            }
            if i > best_len {
                best_len = i;
                best_pos = p;
                if i >= LOOKAHEAD {
                    break;
                }
            }
            let next = if greater { self.rson[p] } else { self.lson[p] };
            if next == NIL {
                if greater {
                    self.rson[p] = r;
                } else {
                    self.lson[p] = r;
                }
                self.dad[r] = p;
                return (best_len, best_pos);
            }
            p = next;
        }
        // `p` equals the new key in every byte: `r` takes its place.
        self.dad[r] = self.dad[p];
        self.lson[r] = self.lson[p];
        self.rson[r] = self.rson[p];
        for c in [self.lson[p], self.rson[p]] {
            if c != NIL {
                self.dad[c] = r;
            }
        }
        self.relink(p, r, key);
        self.dad[p] = NIL;
        self.lson[p] = NIL;
        self.rson[p] = NIL;
        (best_len, best_pos)
    }

    /// Point `p`'s parent (or the root) at `q` instead.
    fn relink(&mut self, p: usize, q: usize, key: usize) {
        let d = self.dad[p];
        if d == NIL {
            self.root[key] = q;
        } else if self.rson[d] == p {
            self.rson[d] = q;
        } else {
            self.lson[d] = q;
        }
    }

    /// Remove position `p` from its tree, if it is still in it.
    fn delete(&mut self, p: usize) {
        let key = usize::from(self.data[p]);
        if self.dad[p] == NIL && self.root[key] != p {
            return;
        }
        let q = if self.rson[p] == NIL {
            self.lson[p]
        } else if self.lson[p] == NIL {
            self.rson[p]
        } else {
            // The predecessor (rightmost of the left subtree) takes `p`'s place.
            let mut q = self.lson[p];
            if self.rson[q] != NIL {
                while self.rson[q] != NIL {
                    q = self.rson[q];
                }
                let d = self.dad[q];
                self.rson[d] = self.lson[q];
                if self.lson[q] != NIL {
                    let c = self.lson[q];
                    self.dad[c] = d;
                }
                self.lson[q] = self.lson[p];
                let c = self.lson[p];
                self.dad[c] = q;
            }
            self.rson[q] = self.rson[p];
            let c = self.rson[p];
            self.dad[c] = q;
            q
        };
        if q != NIL {
            self.dad[q] = self.dad[p];
        }
        self.relink(p, q, key);
        self.dad[p] = NIL;
        self.lson[p] = NIL;
        self.rson[p] = NIL;
    }
}

/// Encode `data` (1..=0xFF_FFFF bytes) as a tagged `0x10` stream with the tree match
/// finder of [`TreeRules`].
pub fn encode_tree(data: &[u8], rules: TreeRules) -> formatkit_core::Result<Vec<u8>> {
    let n = data.len();
    let mut out = Vec::with_capacity(n + n / 8 + 8);
    write_tagged_header(&mut out, 0x10, n)?;
    let mut tree = Tree::new(data, rules.fill);
    // Positions up to `inserted` are in the tree; `found` is the match at `i`.
    let mut found = (0, 0);
    let mut inserted = 0;
    let mut advance = |tree: &mut Tree, upto: usize, found: &mut (usize, usize)| {
        while inserted <= upto && inserted < n {
            if inserted > TREE_MAX_DIST {
                tree.delete(inserted - TREE_MAX_DIST - 1);
            }
            *found = tree.insert(inserted);
            inserted += 1;
        }
    };
    let mut i = 0;
    advance(&mut tree, 0, &mut found);
    while i < n {
        let flag_at = out.len();
        out.push(0);
        for bit in 0..8 {
            if i >= n {
                break;
            }
            let len = found.0.min(n - i);
            if len >= MIN_LEN && i - found.1 >= rules.min_distance {
                out[flag_at] |= 0x80 >> bit;
                let (l, d) = (len - MIN_LEN, i - found.1 - 1);
                out.push(((l << 4) | (d >> 8)) as u8);
                out.push(d as u8);
                i += len;
            } else {
                out.push(data[i]);
                i += 1;
            }
            advance(&mut tree, i, &mut found);
        }
    }
    Ok(out)
}

/// One encoder policy, run only when the ones before it missed.
type Policy<'a> = Box<dyn Fn() -> Option<Vec<u8>> + 'a>;

/// How a stored tagged LZ stream sits in its file, for [`reproduce`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Framing {
    /// `0x11` rather than `0x10`.
    pub extended: bool,
    /// Bytes in front of the stream (a container prefix such as `LZ77`).
    pub prefix: &'static [u8],
    /// Zero bytes pad the stream to a multiple of 4.
    pub pad4: bool,
}

/// Reproduce a stored tagged LZ stream from its decoded bytes with the first encoder
/// policy that gives it byte for byte: every greedy rule set ([`Rules::ALL`]), the
/// stream's own minimum distance with either tie (encoders that never copy from
/// closer), then (`0x10` only) the literal-tail encoders ([`LITERAL_TAIL_RULES`]) and
/// the tree match finder ([`TreeRules::ALL`]). Later
/// policies run only when the earlier ones miss.
pub fn reproduce(stored: &[u8], data: &[u8], framing: Framing) -> crate::reproduce::Outcome {
    let Framing {
        extended,
        prefix,
        pad4,
    } = framing;
    let frame = |s: formatkit_core::Result<Vec<u8>>| {
        s.ok().map(|s| {
            let mut v = [prefix, &s].concat();
            if pad4 {
                v.resize(v.len().next_multiple_of(4), 0);
            }
            v
        })
    };
    let greedy = |r: Rules| {
        frame(if extended {
            encode_extended(data, r)
        } else {
            encode(data, r)
        })
    };
    let mut policies: Vec<(String, Policy)> = Vec::new();
    for r in Rules::ALL {
        policies.push((r.name(), Box::new(move || greedy(r))));
    }
    // A stream without copies (data shorter than the encoder's minimum) is probed at
    // the largest distance.
    let m = min_distance_used(stored.get(prefix.len()..).unwrap_or(&[])).unwrap_or(MAX_DIST);
    if m > 2 {
        for tie in [Tie::Nearest, Tie::Farthest] {
            let r = Rules {
                min_distance: m,
                tie,
            };
            policies.push((r.name(), Box::new(move || greedy(r))));
        }
    }
    if !extended {
        for r in LITERAL_TAIL_RULES {
            policies.push((
                literal_tail_name(r),
                Box::new(move || frame(encode_literal_tail(data, r))),
            ));
        }
        for t in TreeRules::ALL {
            policies.push((t.name(), Box::new(move || frame(encode_tree(data, t)))));
        }
    }
    crate::reproduce::Outcome::first_exact(stored, policies.into_iter().map(|(n, f)| (n, f())))
}

/// The smallest copy distance a tagged `0x10` or `0x11` stream uses, or `None` when it
/// has no copies or does not parse.
///
/// Some shipped encoders never copy from closer than a fixed distance (corpus-derived:
/// streams whose copies all lie at 4, 234 or 255 bytes or more, otherwise greedy).
/// Greedy encoding with the stream's own smallest distance gives the same tokens as the
/// encoder's true limit: a distance the encoder allows but never chose was never the
/// match the rules prefer, so excluding it changes no choice.
pub fn min_distance_used(stream: &[u8]) -> Option<usize> {
    scan_tokens(stream)?.0
}

/// Whether the last copy of a tagged `0x10` or `0x11` stream runs past the declared
/// decoded size (`false` for a stream that does not parse).
///
/// An encoder copies only bytes that exist, so its last token ends exactly at the
/// declared size. A decoder that stops at the declared size still accepts bytes whose
/// final "copy" is longer than what is left; such bytes are plain data that happens to
/// begin like a stream header (a table of small integers, say), not a stream.
pub fn last_copy_overruns(stream: &[u8]) -> bool {
    scan_tokens(stream).is_some_and(|(_, out, n)| out > n)
}

/// Walk the tokens of a tagged `0x10` or `0x11` stream: the smallest copy distance, the
/// bytes its tokens produce, and the declared decoded size.
fn scan_tokens(stream: &[u8]) -> Option<(Option<usize>, usize, usize)> {
    let tag = *stream.first()?;
    if tag != 0x10 && tag != 0x11 {
        return None;
    }
    let mut n = u32::from_le_bytes(stream.get(..4)?.try_into().ok()?) as usize >> 8;
    let mut i = 4;
    if n == 0 {
        n = u32::from_le_bytes(stream.get(4..8)?.try_into().ok()?) as usize;
        i = 8;
    }
    let at = |i: usize| stream.get(i).copied().map(usize::from);
    let (mut out, mut min) = (0usize, None::<usize>);
    while out < n {
        let flags = at(i)?;
        i += 1;
        for bit in 0..8 {
            if out >= n {
                break;
            }
            if flags & (0x80 >> bit) == 0 {
                i += 1;
                out += 1;
                continue;
            }
            let b0 = at(i)?;
            let (len, dist) = if tag == 0x10 {
                i += 2;
                ((b0 >> 4) + 3, ((b0 & 0xF) << 8 | at(i - 1)?) + 1)
            } else {
                match b0 >> 4 {
                    0 => {
                        let (b1, b2) = (at(i + 1)?, at(i + 2)?);
                        i += 3;
                        (
                            ((b0 & 0xF) << 4 | b1 >> 4) + 0x11,
                            ((b1 & 0xF) << 8 | b2) + 1,
                        )
                    }
                    1 => {
                        let (b1, b2, b3) = (at(i + 1)?, at(i + 2)?, at(i + 3)?);
                        i += 4;
                        (
                            ((b0 & 0xF) << 12 | b1 << 4 | b2 >> 4) + 0x111,
                            ((b2 & 0xF) << 8 | b3) + 1,
                        )
                    }
                    l => {
                        let b1 = at(i + 1)?;
                        i += 2;
                        (l + 1, ((b0 & 0xF) << 8 | b1) + 1)
                    }
                }
            };
            out += len;
            min = Some(min.map_or(dist, |m: usize| m.min(dist)));
        }
    }
    Some((min, out, n))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::prelude::*;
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

    #[test]
    fn tree_rules_round_trip_within_the_ring() {
        let mut long = samples();
        long.push((0..12000u32).map(|i| (i % 4093 % 251) as u8).collect());
        for d in long {
            for r in TreeRules::ALL {
                let e = encode_tree(&d, r).unwrap();
                assert_eq!(
                    decode_tagged_lz77(&e, d.len()).unwrap().bytes,
                    d,
                    "{}",
                    r.name()
                );
                // (A run of one byte under a minimum distance can go out as literals.)
                assert!(r.min_distance > 1 || min_distance_used(&e).is_some());
            }
        }
        // A copy never reaches past the ring less the lookahead.
        let mut d: Vec<u8> = (0..4078u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        d.extend_from_slice(&d.clone()[..40]);
        let e = encode_tree(&d, TreeRules::ALL[0]).unwrap();
        assert_eq!(decode_tagged_lz77(&e, d.len()).unwrap().bytes, d);
        assert_eq!(
            encode_tree(b"ab", TreeRules::ALL[0]).unwrap(),
            [0x10, 2, 0, 0, 0, b'a', b'b']
        );
    }

    #[test]
    fn tree_min_distance_writes_runs_as_literals_until_the_lookahead_leaves_them() {
        // Two unique bytes, a 30-byte run, two more unique bytes.
        let mut d = vec![0x08, 0x17];
        d.extend_from_slice(&[0x1F; 30]);
        d.extend_from_slice(&[0x1E, 0x1C]);
        let r = TreeRules {
            fill: Some(0x20),
            min_distance: 2,
        };
        let e = encode_tree(&d, r).unwrap();
        assert_eq!(decode_tagged_lz77(&e, d.len()).unwrap().bytes, d);
        // Literals until 16 run bytes are left (the 18-byte keys of the run positions
        // before are all equal, so only the newest, 1 back, is in the tree), then one
        // 16-byte copy from 2 back, then the two literals.
        assert_eq!(min_distance_used(&e), Some(2));
        let literals = 2 + (30 - 16);
        assert_eq!(e.len(), 4 + 3 + literals + 2 + 2);
    }

    #[test]
    fn literal_tail_differs_only_on_a_repeat_of_the_last_three_bytes() {
        let far2 = LITERAL_TAIL_RULES[0];
        // Ends in a repeat of exactly three earlier bytes: the plain encoder copies
        // them, the literal-tail encoder writes three literals.
        let mut d: Vec<u8> = (0u8..40).collect();
        d.extend(10u8..20);
        d.extend_from_slice(&[0x99, 7, 8, 9]);
        let plain = encode(&d, far2).unwrap();
        let tail = encode_literal_tail(&d, far2).unwrap();
        assert_ne!(plain, tail);
        assert_eq!(tail.len(), plain.len() + 1);
        assert_eq!(tail[tail.len() - 3..], [7, 8, 9]);
        assert_eq!(decode_tagged_lz77(&tail, d.len()).unwrap().bytes, d);
        // A longer match may still reach the last byte.
        let mut e: Vec<u8> = (0u8..40).collect();
        e.extend_from_slice(&[0x99, 6, 7, 8, 9]);
        assert_eq!(
            encode(&e, far2).unwrap(),
            encode_literal_tail(&e, far2).unwrap()
        );
        for s in samples() {
            let t = encode_literal_tail(&s, far2).unwrap();
            assert_eq!(decode_tagged_lz77(&t, s.len()).unwrap().bytes, s);
        }
        // reproduce() names the policy.
        match reproduce(
            &tail,
            &d,
            Framing {
                extended: false,
                prefix: &[],
                pad4: false,
            },
        ) {
            crate::reproduce::Outcome::Exact { variant, .. } => {
                assert_eq!(variant, "min2-far-tail3")
            }
            _ => panic!("literal-tail stream not reproduced"),
        }
    }

    #[test]
    fn last_copy_overrun_marks_plain_data() {
        // Encoder output never overruns, in either form.
        for d in samples() {
            for r in Rules::ALL {
                assert!(!last_copy_overruns(&encode(&d, r).unwrap()));
                assert!(!last_copy_overruns(&encode_extended(&d, r).unwrap()));
            }
        }
        // Four little-endian words 0x11, 0x10, 0x13, 0: read as a stream this is the
        // 8-byte header form declaring 16 bytes, three literals and a 17-byte copy.
        let words: Vec<u8> = [0x11u32, 0x10, 0x13, 0]
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        assert!(last_copy_overruns(&words));
        assert!(!last_copy_overruns(&[0x10, 0, 0, 0]));
        assert!(!last_copy_overruns(b"plain"));
    }

    #[test]
    fn min_distance_used_reads_both_forms() {
        for d in samples() {
            for r in Rules::ALL {
                for (enc, tag) in [
                    (encode(&d, r).unwrap(), 0x10),
                    (encode_extended(&d, r).unwrap(), 0x11),
                ] {
                    assert_eq!(enc[0], tag);
                    let m = min_distance_used(&enc);
                    assert!(m.is_some_and(|m| m >= r.min_distance), "{r:?}");
                }
            }
            // A far minimum is honoured and read back.
            let r = Rules {
                min_distance: 255,
                tie: Tie::Nearest,
            };
            let enc = encode(&d, r).unwrap();
            assert_eq!(decode_tagged_lz77(&enc, 1 << 24).unwrap().bytes, d);
            assert!(min_distance_used(&enc).is_some_and(|m| m >= 255));
        }
        assert_eq!(min_distance_used(&[0x10, 0, 0, 0]), None);
    }
}
