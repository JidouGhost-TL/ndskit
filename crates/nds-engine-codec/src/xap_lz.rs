//! The LZSS codec of `XapA` archive members tagged `…2` (see `nds-engine-archive`).
//!
//! From the engine's member decoder: the member starts with a u32 equal to its stored
//! size, then the stream. A flag byte is read LSB first, a new one after every eight
//! tokens; a clear bit is one literal byte; a set bit reads a u16 LE `v`, `n = v >> 12`:
//! `n == 0` is a match of `next byte + 0x12` bytes (three bytes consumed), otherwise of
//! `n + 2` bytes; the distance is `v & 0xFFF`, copied byte by byte, until the decoded
//! size is reached.
//!
//! The shipped encoder (corpus-derived) is a binary-tree LZSS over a 4096-byte ring
//! (lookahead 0x111, matches longer than 2 bytes, the first longest match found along
//! the tree path, no pre-filled history); it opens a new flag byte after every eighth
//! token, so a stream of a multiple of eight tokens ends with one unused `0x00` flag
//! byte, which the stored size counts.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{err, Result};

const N: usize = 4096;
const F: usize = 0x111;
const THRESHOLD: usize = 2;
const NIL: usize = N;

/// Decode a member's stored bytes (size prefix included) to `size` bytes. The stream
/// must use the stored bytes exactly (the trailing unused flag byte allowed only where
/// the encoder writes it).
pub fn decode_member(stored: &[u8], size: usize) -> Result<Vec<u8>> {
    let prefix = stored
        .get(..4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
        .ok_or_else(|| crate::CodecError("xap-lz: short member".into()))?;
    if prefix != stored.len() {
        return err(format!(
            "xap-lz: size prefix {prefix}, member is {} bytes",
            stored.len()
        ));
    }
    let s = &stored[4..];
    let (out, used) = decode_stream(s, size)?;
    if used != s.len() {
        return err(format!("xap-lz: stream uses {used} of {} bytes", s.len()));
    }
    Ok(out)
}

/// Decode one stream; returns the output and the bytes consumed (with the trailing
/// unused flag byte when the token count is a multiple of eight).
pub fn decode_stream(s: &[u8], size: usize) -> Result<(Vec<u8>, usize)> {
    let get = |p: usize| -> Result<u8> {
        s.get(p)
            .copied()
            .ok_or_else(|| crate::CodecError("xap-lz: stream truncated".into()))
    };
    let mut out = Vec::with_capacity(size);
    let mut p = 0;
    let mut flags = 0u8;
    let mut tokens = 0usize;
    while out.len() < size {
        if tokens.is_multiple_of(8) {
            flags = get(p)?;
            p += 1;
        }
        if flags >> (tokens % 8) & 1 == 0 {
            out.push(get(p)?);
            p += 1;
        } else {
            let v = u16::from(get(p)?) | u16::from(get(p + 1)?) << 8;
            let n = (v >> 12) as usize;
            let len = if n == 0 {
                let l = get(p + 2)? as usize + 0x12;
                p += 3;
                l
            } else {
                p += 2;
                n + 2
            };
            let d = (v & 0xFFF) as usize;
            if d == 0 || d > out.len() {
                return err(format!("xap-lz: distance {d} before the output start"));
            }
            if out.len() + len > size {
                return err("xap-lz: match overruns the decoded size");
            }
            let start = out.len() - d;
            for k in 0..len {
                let b = out[start + k];
                out.push(b);
            }
        }
        tokens += 1;
    }
    if tokens.is_multiple_of(8) && s.get(p) == Some(&0) {
        p += 1;
    }
    Ok((out, p))
}

struct Tree {
    buf: Vec<u8>,
    lson: Vec<usize>,
    rson: Vec<usize>,
    dad: Vec<usize>,
    match_len: usize,
    match_pos: usize,
}

impl Tree {
    fn insert(&mut self, r: usize) {
        let mut cmp: i32 = 1;
        let mut p = N + 1 + self.buf[r] as usize;
        self.rson[r] = NIL;
        self.lson[r] = NIL;
        self.match_len = 0;
        loop {
            if cmp >= 0 {
                if self.rson[p] != NIL {
                    p = self.rson[p];
                } else {
                    self.rson[p] = r;
                    self.dad[r] = p;
                    return;
                }
            } else if self.lson[p] != NIL {
                p = self.lson[p];
            } else {
                self.lson[p] = r;
                self.dad[r] = p;
                return;
            }
            let mut i = 1;
            while i < F {
                cmp = i32::from(self.buf[r + i]) - i32::from(self.buf[p + i]);
                if cmp != 0 {
                    break;
                }
                i += 1;
            }
            if i > self.match_len {
                self.match_pos = p;
                self.match_len = i;
                if i >= F {
                    break;
                }
            }
        }
        self.dad[r] = self.dad[p];
        self.lson[r] = self.lson[p];
        self.rson[r] = self.rson[p];
        let (l, rr) = (self.lson[p], self.rson[p]);
        self.dad[l] = r;
        self.dad[rr] = r;
        let dp = self.dad[p];
        if self.rson[dp] == p {
            self.rson[dp] = r;
        } else {
            self.lson[dp] = r;
        }
        self.dad[p] = NIL;
    }

    fn delete(&mut self, p: usize) {
        if self.dad[p] == NIL {
            return;
        }
        let q;
        if self.rson[p] == NIL {
            q = self.lson[p];
        } else if self.lson[p] == NIL {
            q = self.rson[p];
        } else {
            let mut qq = self.lson[p];
            if self.rson[qq] != NIL {
                while self.rson[qq] != NIL {
                    qq = self.rson[qq];
                }
                let dq = self.dad[qq];
                self.rson[dq] = self.lson[qq];
                let lq = self.lson[qq];
                self.dad[lq] = dq;
                self.lson[qq] = self.lson[p];
                let lp = self.lson[p];
                self.dad[lp] = qq;
            }
            self.rson[qq] = self.rson[p];
            let rp = self.rson[p];
            self.dad[rp] = qq;
            q = qq;
        }
        self.dad[q] = self.dad[p];
        let dp = self.dad[p];
        if self.rson[dp] == p {
            self.rson[dp] = q;
        } else {
            self.lson[dp] = q;
        }
        self.dad[p] = NIL;
    }
}

enum Token {
    Lit(u8),
    Copy(usize, usize),
}

/// The shipped encoder's stream for `data` (no size prefix; see [`encode_member`]).
pub fn encode_stream(data: &[u8]) -> Vec<u8> {
    let mut t = Tree {
        buf: vec![0; N + F - 1],
        lson: vec![NIL; N + 1],
        rson: vec![NIL; N + 257],
        dad: vec![NIL; N + 1],
        match_len: 0,
        match_pos: 0,
    };
    let n = data.len();
    let (mut s, mut r, mut pos, mut len) = (0usize, N - F, 0usize, 0usize);
    while len < F && pos < n {
        t.buf[r + len] = data[pos];
        pos += 1;
        len += 1;
    }
    let mut toks = Vec::new();
    if len > 0 {
        t.insert(r);
    }
    let mut produced = 0usize;
    while len > 0 {
        let ml = t.match_len.min(len);
        let d = (r + N - t.match_pos) & (N - 1);
        let last = if ml <= THRESHOLD || d == 0 || d > produced {
            toks.push(Token::Lit(t.buf[r]));
            1
        } else {
            toks.push(Token::Copy(ml, d));
            ml
        };
        let mut i = 0;
        while i < last && pos < n {
            let c = data[pos];
            pos += 1;
            t.delete(s);
            t.buf[s] = c;
            if s < F - 1 {
                t.buf[s + N] = c;
            }
            s = (s + 1) & (N - 1);
            r = (r + 1) & (N - 1);
            t.insert(r);
            i += 1;
        }
        while i < last {
            t.delete(s);
            s = (s + 1) & (N - 1);
            r = (r + 1) & (N - 1);
            len -= 1;
            if len > 0 {
                t.insert(r);
            }
            i += 1;
        }
        produced += last;
    }
    let mut out = Vec::with_capacity(n / 2 + 8);
    for grp in toks.chunks(8) {
        let at = out.len();
        out.push(0);
        let mut f = 0u8;
        for (b, tok) in grp.iter().enumerate() {
            match *tok {
                Token::Lit(c) => out.push(c),
                Token::Copy(l, d) => {
                    f |= 1 << b;
                    if l <= 17 {
                        out.extend_from_slice(&((((l - 2) << 12) | d) as u16).to_le_bytes());
                    } else {
                        out.extend_from_slice(&(d as u16).to_le_bytes());
                        out.push((l - 0x12) as u8);
                    }
                }
            }
        }
        out[at] = f;
    }
    if toks.len().is_multiple_of(8) {
        out.push(0);
    }
    out
}

/// A member's stored bytes for `data`: size prefix and [`encode_stream`].
pub fn encode_member(data: &[u8]) -> Vec<u8> {
    let s = encode_stream(data);
    let mut v = ((s.len() + 4) as u32).to_le_bytes().to_vec();
    v.extend_from_slice(&s);
    v
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn round_trip() {
        for d in [
            Vec::new(),
            b"abcdefgh".to_vec(),
            b"abcabcabcabcabcabcabc".repeat(40),
            (0..30000u32).map(|i| (i * i % 251) as u8).collect(),
            vec![0u8; 5000],
        ] {
            let m = encode_member(&d);
            assert_eq!(decode_member(&m, d.len()).unwrap(), d);
        }
    }
}
