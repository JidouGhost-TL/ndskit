//! Engine voice streams: `STRM`-signed files without a NITRO-System header, holding the
//! frames of a transform speech codec. One product stores its spoken lines this way in
//! the `strm` section of its sound archive; its own player reads them, not the NITRO
//! stream library.
//!
//! Everything here comes from our decompile of that player and decoder, checked
//! sample for sample against the retail decoder's machine code run in an emulator on
//! every corpus stream:
//!
//! - **Container.** `"STRM"`, then frames of `bitrate / 400` bytes (the player reads
//!   `(bitrate / 50) >> 3` bytes per chunk from offset 4; its bit rate is the constant
//!   [`PLAYER_BITRATE`]). Nothing else: the file is rebuilt from its frames.
//! - **Output.** 640 signed 16-bit samples per frame, played on one channel as PCM16 at
//!   timer [`PLAYER_TIMER`]. The decoder keeps 320 samples of overlap and a 32-bit
//!   noise seed between frames; both are reset when a stream starts.
//! - **Frame.** The bit stream is the frame's little-endian 16-bit units, most
//!   significant bit first. A 5-bit value gives the first of 28 region powers, 27
//!   tree-coded differences the rest; a 5-bit rate-control count follows. The bit
//!   allocation searches an offset over the powers (8 bit costs per category), then
//!   builds a 31-step list of category changes, of which the rate-control count is
//!   applied. A power shift chosen from the largest power picks each region's scale.
//!   Regions of category 0..6 hold tree-coded vectors of 2, 4 or 5 quantized values
//!   (split by multiply-and-shift by the category's radix, then signed); categories 5
//!   and up are filled with seeded noise where a value is zero, 7 entirely. A region
//!   whose vector would read past the frame becomes category 7. Region values cover
//!   560 of 640 coefficients.
//! - **Synthesis.** A fixed-point 640-point transform (pre-rotation, radix-2 stages
//!   down to 10, 5-point kernels, recombination stages, then the power shift), then a
//!   640-tap window that overlaps the first half with the stored half and saturates.
#[allow(unused_imports)]
use crate::prelude::*;
use crate::voice_tables as t;
use crate::WaveError;

/// File signature (the four bytes the sound archive's stream entries start with).
pub const SIGNATURE: [u8; 4] = *b"STRM";
/// Bit rate the player decodes every stream at.
pub const PLAYER_BITRATE: u32 = 24_000;
/// Channel timer the player plays the decoded samples at.
pub const PLAYER_TIMER: u16 = 0x200;
/// Samples per frame.
pub const FRAME_SAMPLES: usize = 640;
const OVERLAP: usize = 320;
const REGIONS: usize = 28;
const SEED_RESET: u32 = 0x0001_0001;
const SEED_MUL: u32 = 0x0001_0dcd;

/// Bytes per frame at `bitrate` (the decoder's own multiply-and-shift).
pub fn frame_bytes(bitrate: u32) -> usize {
    (((u64::from(bitrate) * 0x51eb_851f) >> 32) >> 7) as usize
}

/// A voice stream: the signature and its frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceStream {
    pub bitrate: u32,
    pub frames: Vec<Vec<u8>>,
}

impl VoiceStream {
    /// `"STRM"` not followed by the NITRO byte-order mark, and a whole number of frames.
    pub fn probe(d: &[u8]) -> bool {
        let fb = frame_bytes(PLAYER_BITRATE);
        d.len() >= 4 + fb
            && d.starts_with(&SIGNATURE)
            && d[4..6] != [0xff, 0xfe]
            && (d.len() - 4).is_multiple_of(fb)
    }

    /// Split a stream at the player's bit rate; every frame must decode.
    pub fn parse(d: &[u8]) -> Result<Self, WaveError> {
        if !Self::probe(d) {
            return Err(WaveError::Inconsistent(
                "not a voice stream (signature or frame size)".into(),
            ));
        }
        let fb = frame_bytes(PLAYER_BITRATE);
        let s = Self {
            bitrate: PLAYER_BITRATE,
            frames: d[4..].chunks(fb).map(<[u8]>::to_vec).collect(),
        };
        s.decode()?;
        Ok(s)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = SIGNATURE.to_vec();
        for f in &self.frames {
            out.extend_from_slice(f);
        }
        out
    }

    /// Every frame through one [`Decoder`], from a fresh state.
    pub fn decode(&self) -> Result<Vec<i16>, WaveError> {
        let mut dec = Decoder::new();
        let mut out = Vec::with_capacity(self.frames.len() * FRAME_SAMPLES);
        let mut pcm = [0i16; FRAME_SAMPLES];
        for f in &self.frames {
            dec.decode_frame(f, self.bitrate, &mut pcm)?;
            out.extend_from_slice(&pcm);
        }
        Ok(out)
    }

    /// Playback rate of the decoded samples (the channel timer's rate).
    pub fn sample_rate() -> u32 {
        crate::rate_from_timer(crate::SND_TIMER_CLOCK, PLAYER_TIMER).unwrap_or(0)
    }

    /// Mono 16-bit WAV of [`VoiceStream::decode`].
    pub fn to_wav(&self) -> Result<Vec<u8>, WaveError> {
        crate::wav::write(Self::sample_rate(), 1, 16, &self.decode()?, None)
    }
}

/// Decoder state carried between frames.
#[derive(Debug, Clone)]
pub struct Decoder {
    overlap: [i16; OVERLAP],
    seed: u32,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

fn bad(what: &'static str, value: i64) -> WaveError {
    WaveError::InvalidField {
        what,
        value: value as u64,
    }
}

struct Bits {
    w: Vec<u32>,
    p: usize,
}

impl Bits {
    fn new(f: &[u8], words: usize) -> Self {
        let mut w: Vec<u32> = (0..words)
            .map(|i| {
                let b = |k: usize| u32::from(f.get(4 * i + k).copied().unwrap_or(0));
                (b(1) << 24) | (b(0) << 16) | (b(3) << 8) | b(2)
            })
            .collect();
        // The retail decoder may load (but never use) the word after the frame.
        w.extend_from_slice(&[0; 4]);
        Self { w, p: 0 }
    }
    fn bit(&mut self) -> Result<u32, WaveError> {
        let w = *self
            .w
            .get(self.p >> 5)
            .ok_or_else(|| bad("voice frame bit position", self.p as i64))?;
        let b = (w >> (31 - (self.p & 31))) & 1;
        self.p += 1;
        Ok(b)
    }
    fn bits5(&mut self) -> Result<i32, WaveError> {
        let mut v = 0;
        for _ in 0..5 {
            v = ((v & 0x7fff) << 1) | self.bit()?;
        }
        Ok(v as i32)
    }
}

/// The low 16 bits (what a halfword store keeps).
fn s16(x: i64) -> i16 {
    x as i16
}
/// `(x >> 16)` of a product sum computed in 32 bits, as stored in 16 bits.
fn m16(x: i64) -> i16 {
    ((x as i32) >> 16) as i16
}
/// An arithmetic shift of a product sum computed in 32 bits.
fn asr32(x: i64, s: i32) -> i64 {
    i64::from((x as i32) >> s)
}
fn tdiv2(a: i32) -> i32 {
    a / 2
}
fn cat_bits(c: i32) -> Result<i32, WaveError> {
    t::BITS_PER_CAT
        .get((c + 1) as usize)
        .copied()
        .ok_or_else(|| bad("voice category", i64::from(c)))
}

fn allocate(nbits: i32, rms: &[i32; REGIONS]) -> Result<([i32; REGIONS], [usize; 31]), WaveError> {
    let nbits = if nbits > 640 {
        (((nbits - 640) * 5) >> 3) + 640
    } else {
        nbits
    };
    let clamp = |v: i32| v.clamp(0, 7);
    let (mut off, mut step) = (-32i32, 32i32);
    while step > 0 {
        let mut tot = 0i32;
        for r in rms {
            tot += cat_bits(clamp(tdiv2(off + step - r)))?;
        }
        if tot as u32 >= (nbits - 32) as u32 {
            off += step;
        }
        step /= 2;
    }
    let mut c1 = [0i32; REGIONS];
    for (c, r) in c1.iter_mut().zip(rms) {
        *c = clamp(tdiv2(off - r));
    }
    let mut c2 = c1;
    let mut b1 = 0i32;
    for &c in &c1 {
        b1 += cat_bits(c)?;
    }
    let mut b2 = b1;
    let (mut lo, mut hi) = (32usize, 32usize);
    let mut buf = [0usize; 64];
    for _ in 0..31 {
        if (b1 + b2) as u32 > (2 * nbits) as u32 {
            let (mut best, mut idx) = (10_000i32, 27usize);
            for i in (0..REGIONS).rev() {
                if c2[i] < 7 {
                    let v = rms[i] + 2 * c2[i];
                    if v < best {
                        best = v;
                        idx = i;
                    }
                }
            }
            buf[hi] = idx;
            let o = c2[idx];
            c2[idx] = o + 1;
            b2 = b2 - cat_bits(o)? + cat_bits(o + 1)?;
            hi += 1;
        } else {
            let (mut best, mut idx) = (10_000i32, 0usize);
            for i in 0..REGIONS {
                if c1[i] != 0 {
                    let v = -(rms[i] + 2 * c1[i]);
                    if v < best {
                        best = v;
                        idx = i;
                    }
                }
            }
            let o = c1[idx];
            c1[idx] = o - 1;
            lo -= 1;
            buf[lo] = idx;
            b1 = b1 - cat_bits(o)? + cat_bits(o - 1)?;
        }
    }
    let mut order = [0usize; 31];
    order.copy_from_slice(&buf[lo..lo + 31]);
    Ok((c1, order))
}

fn digits(cat: usize, code: u32) -> [u32; 5] {
    let rad = u32::from(t::RADIX[cat]);
    let rc = u32::from(t::RECIP[cat]);
    let d = |x: u32| x.wrapping_mul(rc) >> 16;
    match cat {
        0..=2 => {
            let q = d(code);
            [q - d(q) * rad, code - q * rad, 0, 0, 0]
        }
        3 => {
            let (a, b, c) = (d(code), d(d(code)), d(d(d(code))));
            [c - d(c) * 5, b - c * 5, a - b * 5, code - a * 5, 0]
        }
        4 => [
            (code >> 6) & 3,
            (code >> 4) & 3,
            (code >> 2) & 3,
            code & 3,
            0,
        ],
        5 => {
            let a = d(code);
            let b = d(a);
            let c = d(b);
            let e = d(c);
            [e - d(e) * 3, c - e * 3, b - c * 3, a - b * 3, code - a * 3]
        }
        _ => [
            (code >> 4) & 1,
            (code >> 3) & 1,
            (code >> 2) & 1,
            (code >> 1) & 1,
            code & 1,
        ],
    }
}

impl Decoder {
    /// The state a stream starts from.
    pub fn new() -> Self {
        Self {
            overlap: [0; OVERLAP],
            seed: SEED_RESET,
        }
    }

    /// Decode one frame into 640 samples.
    pub fn decode_frame(
        &mut self,
        frame: &[u8],
        bitrate: u32,
        out: &mut [i16; FRAME_SAMPLES],
    ) -> Result<(), WaveError> {
        let fb = frame_bytes(bitrate);
        if frame.len() < fb {
            return Err(WaveError::Truncated {
                what: "voice frame",
                need: fb,
                have: frame.len(),
            });
        }
        let mut b = Bits::new(frame, fb / 4);
        let mut rms = [0i32; REGIONS];
        rms[0] = b.bits5()? - 7;
        for i in 1..REGIONS {
            let row = (i - 1).min(12) * 48;
            let mut v = 0i32;
            loop {
                let k = row + 2 * v as usize + b.bit()? as usize;
                v = i32::from(
                    *t::RMS_TREE
                        .get(k)
                        .ok_or_else(|| bad("voice power code", k as i64))?,
                );
                if v <= 0 {
                    break;
                }
            }
            rms[i] = rms[i - 1] - v - 12;
        }
        let extra = b.bits5()? as usize;
        let (mut cats, order) = allocate(fb as i32 * 8 - b.p as i32, &rms)?;
        for &r in order.iter().take(extra) {
            cats[r] += 1;
        }
        let mut m = rms.iter().copied().max().unwrap_or(0).max(0) + 0x18;
        let mut e = 9i32;
        while e >= 0 && m > 0x1c {
            m -= 2;
            e -= 1;
        }
        let mut scale = [0i32; REGIONS];
        for (s, r) in scale.iter_mut().zip(&rms) {
            let k = r + 2 * e + 24;
            *s = i32::from(
                *usize::try_from(k)
                    .ok()
                    .and_then(|k| t::SCALE.get(k))
                    .ok_or_else(|| bad("voice scale index", i64::from(k)))?,
            );
        }
        let mut coef = [0i16; FRAME_SAMPLES];
        self.coefficients(&mut b, fb * 8, &scale, &cats, &mut coef)?;
        let y = transform(&mut coef, e);
        self.window(&y, out);
        Ok(())
    }

    fn coefficients(
        &mut self,
        b: &mut Bits,
        total_bits: usize,
        scale: &[i32; REGIONS],
        cats: &[i32; REGIONS],
        coef: &mut [i16; FRAME_SAMPLES],
    ) -> Result<(), WaveError> {
        let end_word = total_bits >> 5;
        for i in 0..REGIONS {
            let mut cat = usize::try_from(cats[i])
                .ok()
                .filter(|&c| c <= 7)
                .ok_or_else(|| bad("voice category", i64::from(cats[i])))?;
            let base = 20 * i;
            if cat < 7 {
                let tree = usize::from(t::TREE_OFF[cat]);
                let mut w = base;
                for _ in 0..t::NVEC[cat] {
                    let mut idx = 0i32;
                    loop {
                        let k = tree + idx as usize + b.bit()? as usize;
                        idx = i32::from(
                            *t::TREE
                                .get(k)
                                .ok_or_else(|| bad("voice vector code", k as i64))?,
                        );
                        if idx <= 0 {
                            break;
                        }
                    }
                    if (b.p >> 5) + 1 > end_word {
                        cat = 7;
                        break;
                    }
                    let dig = digits(cat, (-idx) as u32);
                    for &dg in dig.iter().take(usize::from(t::DIM[cat])) {
                        let mut v = 0i16;
                        if dg != 0 {
                            let lv = *t::LEVELS[cat]
                                .get(dg as usize)
                                .ok_or_else(|| bad("voice level", i64::from(dg)))?;
                            v = asr32(i64::from(scale[i]) * i64::from(lv), 12) as i16;
                            if b.bit()? == 0 {
                                v = v.wrapping_neg();
                            }
                        }
                        coef[w] = v;
                        w += 1;
                    }
                }
            }
            if cat >= 5 {
                self.seed = self.seed.wrapping_mul(SEED_MUL);
                let lvl = i32::from(t::NOISE[cat - 5]);
                let v = (scale[i].wrapping_mul(lvl).wrapping_shl(1)) >> 16;
                let (pos, neg) = (v as i16, (-v) as i16);
                for (j, sh) in (1..=20u32).rev().enumerate() {
                    let c = &mut coef[base + j];
                    if cat < 7 && *c != 0 {
                        continue;
                    }
                    *c = if (self.seed >> sh) & 1 != 0 { pos } else { neg };
                }
            }
        }
        Ok(())
    }

    fn window(&mut self, y: &[i16; FRAME_SAMPLES], out: &mut [i16; FRAME_SAMPLES]) {
        let sat = |v: i64| v.clamp(-0x8000, 0x7fff) as i16;
        for k in 0..OVERLAP {
            let w1 = i64::from(t::WIN[k]);
            let w2 = i64::from(t::WIN[639 - k]);
            let yy = i64::from(y[319 - k]);
            let st = i64::from(self.overlap[k]);
            out[k] = sat(asr32(w1 * yy + w2 * st + 0x8000, 13));
            out[639 - k] = sat(asr32(w2 * yy - w1 * st + 0x8000, 13));
        }
        self.overlap.copy_from_slice(&y[OVERLAP..]);
    }
}

/// The 640-point fixed-point transform; `x` is used as scratch.
fn transform(x: &mut [i16; FRAME_SAMPLES], e: i32) -> [i16; FRAME_SAMPLES] {
    let c = |j: usize| i64::from(t::COS[j]);
    let sn = |j: usize| i64::from(t::SIN[j]);
    let g = |x: &[i16; FRAME_SAMPLES], i: usize| i64::from(x[i]);
    // Pre-rotation.
    let (mut p, mut q, mut j) = (0usize, 640usize, 0usize);
    for _ in 0..40 {
        let v = g(x, p) >> 1;
        x[p] = m16(v * c(j) + 0x8000);
        x[q - 1] = m16(-v * sn(j) + 0x8000);
        let v = g(x, p + 1) >> 1;
        x[p + 1] = m16(v * c(j + 1) + 0x8000);
        q -= 2;
        x[q] = m16(v * sn(j + 1) + 0x8000);
        p += 2;
        j += 2;
    }
    for _ in 0..120 {
        let (s3, s4) = (g(x, q - 1) >> 1, g(x, p) >> 1);
        x[p] = m16(s4 * c(j) + s3 * sn(j) + 0x8000);
        x[q - 1] = m16(-s4 * sn(j) + s3 * c(j) + 0x8000);
        q -= 2;
        let (s3, s4) = (g(x, q) >> 1, g(x, p + 1) >> 1);
        x[p + 1] = m16(s4 * c(j + 1) + s3 * sn(j + 1) + 0x8000);
        x[q] = m16(s4 * sn(j + 1) - s3 * c(j + 1) + 0x8000);
        p += 2;
        j += 2;
    }
    for b in [0usize, 320] {
        for k in 0..80 {
            let (s3, s4, s5, s6) = (
                g(x, b + k),
                g(x, b + 319 - k),
                g(x, b + 159 - k),
                g(x, b + 160 + k),
            );
            x[b + k] = s16((s3 + s4) >> 1);
            x[b + 160 + k] = s16((s3 - s4) >> 1);
            x[b + 159 - k] = s16((s5 + s6) >> 1);
            x[b + 319 - k] = s16((s5 - s6) >> 1);
        }
    }
    // Radix-2 stages 160 .. 20.
    let (mut st, mut tw, mut l) = (0usize, 480usize, 160usize);
    loop {
        let mut p = 0usize;
        while p < 640 {
            for _ in 0..t::STAGE[st] {
                let h = l / 2;
                for k in 0..l / 4 {
                    let (a, bb, cc, d) = (
                        g(x, p + k),
                        g(x, p + l - 1 - k),
                        g(x, p + h - 1 - k),
                        g(x, p + h + k),
                    );
                    x[p + k] = s16(a + bb);
                    x[p + h + k] = s16(a - bb);
                    x[p + h - 1 - k] = s16(cc + d);
                    x[p + l - 1 - k] = s16(cc - d);
                }
                p += l;
            }
            for _ in 0..t::STAGE[st + 1] {
                let (mut q, mut j, mut pp) = (p + l, tw, p);
                for _ in 0..l / 4 {
                    let (s3, s4) = (g(x, q - 1), g(x, pp));
                    x[pp] = m16(s4 * c(j) + s3 * sn(j) + 0x8000);
                    x[q - 1] = m16(-s4 * sn(j) + s3 * c(j) + 0x8000);
                    q -= 2;
                    let (s3, s4) = (g(x, q), g(x, pp + 1));
                    x[pp + 1] = m16(s4 * c(j + 1) + s3 * sn(j + 1) + 0x8000);
                    x[q] = m16(s4 * sn(j + 1) - s3 * c(j + 1) + 0x8000);
                    pp += 2;
                    j += 2;
                }
                p += l;
            }
            st += 2;
        }
        tw += l / 2;
        l /= 2;
        if l <= 0x13 {
            break;
        }
    }
    // Stage 10.
    let mut p = 0usize;
    loop {
        for _ in 0..t::STAGE[st] {
            for (a, b2) in [(0usize, 9usize), (1, 8)] {
                let (s3, s4, s5, s6) =
                    (g(x, p + a), g(x, p + b2), g(x, p + 4 - a), g(x, p + 5 + a));
                x[p + a] = s16(s3 + s4);
                x[p + 5 + a] = s16(s3 - s4);
                x[p + 4 - a] = s16(s5 + s6);
                x[p + b2] = s16(s5 - s6);
            }
            let (s3, s4) = (g(x, p + 2), g(x, p + 7));
            x[p + 2] = s16(s3 + s4);
            x[p + 7] = s16(s3 - s4);
            p += 10;
        }
        for k in 0..5 {
            let (cc, ss) = (c(tw + k), sn(tw + k));
            let (s4, s3) = (g(x, p + k), g(x, p + 9 - k));
            x[p + k] = m16(s4 * cc + s3 * ss + 0x8000);
            x[p + 9 - k] = if k % 2 == 0 {
                m16(s4 * ss - s3 * cc + 0x8000)
            } else {
                m16(-s4 * ss + s3 * cc + 0x8000)
            };
        }
        p += 10;
        st += 2;
        if p >= 640 {
            break;
        }
    }
    // 5-point kernels.
    let k58 = if e - 1 > 7 { 2 } else { 1 };
    let shift = (e - 1) - k58;
    let mut y = [0i16; FRAME_SAMPLES];
    let (c70, c74, c78) = (0x678e_i64, 0x4b3d_i64, 0x79bc_i64);
    let (c7c, c80, c84, c88) = (0x7e6d_i64, 0x3a1c_i64, 0x5a82_i64, 0x1406_i64);
    let s = k58 + 15;
    let k58 = k58 as u32;
    let (mut p, mut o) = (0usize, 0usize);
    loop {
        for _ in 0..t::STAGE[st] {
            let (x0, x1, x2, x3, x4) =
                (g(x, p), g(x, p + 1), g(x, p + 2), g(x, p + 3), g(x, p + 4));
            p += 5;
            y[o] = s16((x4 + x3 + x2 + x0 + x1) >> k58);
            y[o + 1] = s16(asr32((x0 - x4) * c78 + (x1 - x3) * c74, s));
            y[o + 2] = s16(asr32(
                (x4 + x0) * c70 - (x1 + x3) * (c70 - 0x4000) + x2 * -0x8000,
                s,
            ));
            y[o + 3] = s16(asr32((x3 - x1) * c78 + (x0 - x4) * c74, s));
            y[o + 4] = s16(asr32(
                (x4 + x0) * (c70 - 0x4000) - (x1 + x3) * c70 + x2 * 0x8000,
                s,
            ));
            o += 5;
        }
        st += 2;
        if p >= 640 {
            break;
        }
        let (x0, x1, x2, x3, x4) = (g(x, p), g(x, p + 1), g(x, p + 2), g(x, p + 3), g(x, p + 4));
        p += 5;
        let t7 = x2 * c84;
        y[o] = s16(asr32(
            x4 * c88 + x3 * c80 + t7 + x0 * c7c + x1 * (c7c - 0xc60),
            s,
        ));
        y[o + 1] = s16(asr32(
            x4 * -c80 + x3 * -c7c + (x0 * (c7c - 0xc60) + x1 * c88) - t7,
            s,
        ));
        y[o + 2] = s16(asr32((x4 + x3 + x0 - x1) * c84 - t7, s));
        y[o + 3] = s16(asr32(
            x4 * (0xc60 - c7c) + x3 * c88 + t7 + x0 * c80 + x1 * -c7c,
            s,
        ));
        y[o + 4] = s16(asr32(
            x4 * c7c + x3 * (0xc60 - c7c) + t7 + x0 * c88 + x1 * -c80,
            s,
        ));
        o += 5;
    }
    // Permutation y -> x.
    let (mut pi, mut src) = (0usize, 0usize);
    while src < 640 {
        for _ in 0..t::PERM[pi] {
            for (k, &m) in [0usize, 5, 1, 6, 2, 7, 3, 8, 4, 9].iter().enumerate() {
                x[src + k] = y[src + m];
            }
            src += 10;
        }
        pi += 1;
        let gy = |i: usize| i64::from(y[src + i]);
        x[src] = y[src];
        x[src + 1] = s16(gy(1) + gy(9));
        x[src + 2] = s16(gy(1) - gy(9));
        x[src + 3] = s16(gy(2) - gy(8));
        x[src + 4] = s16(gy(2) + gy(8));
        x[src + 5] = s16(gy(3) + gy(7));
        x[src + 6] = s16(gy(3) - gy(7));
        x[src + 7] = s16(gy(4) - gy(6));
        x[src + 8] = s16(gy(4) + gy(6));
        x[src + 9] = y[src + 5];
        src += 10;
    }
    // Recombination stages 10 .. 80, ping-ponging between x and y.
    let mut l = 10usize;
    let mut from_x = true;
    loop {
        let (sb, db): (&[i16; FRAME_SAMPLES], &mut [i16; FRAME_SAMPLES]) =
            if from_x { (&*x, &mut y) } else { (&y, &mut *x) };
        recombine(sb, db, l, &mut pi);
        from_x = !from_x;
        l *= 2;
        if l > 80 {
            break;
        }
    }
    // After an even number of stages the data is back in x.
    let src: &[i16; FRAME_SAMPLES] = if from_x { x } else { &y };
    let src = *src;
    let sh = |v: i64| -> i16 {
        if shift < 1 {
            (v << (-shift)) as i16
        } else {
            (v >> shift) as i16
        }
    };
    let gs = |i: usize| i64::from(src[i]);
    let mut out = [0i16; FRAME_SAMPLES];
    out[0] = sh(gs(0));
    out[1] = sh(gs(160) + gs(639));
    out[2] = sh(gs(160) - gs(639));
    let mut o = 3usize;
    for i in 1..160 {
        out[o] = sh(gs(i) - gs(480 - i));
        out[o + 1] = sh(gs(i) + gs(480 - i));
        out[o + 2] = sh(gs(160 + i) + gs(639 - i));
        out[o + 3] = sh(gs(160 + i) - gs(639 - i));
        o += 4;
    }
    out[639] = sh(-gs(320));
    out
}

fn recombine(s: &[i16; FRAME_SAMPLES], d: &mut [i16; FRAME_SAMPLES], l: usize, pi: &mut usize) {
    let g = |i: usize| i64::from(s[i]);
    let (mut sp, mut dp) = (0usize, 0usize);
    loop {
        for _ in 0..t::PERM[*pi] {
            for k in 0..l {
                d[dp + 2 * k] = s[sp + k];
                d[dp + 2 * k + 1] = s[sp + l + k];
            }
            sp += 2 * l;
            dp += 2 * l;
        }
        *pi += 1;
        if sp >= 640 {
            break;
        }
        let b2 = 2 * l;
        d[dp] = s[sp];
        d[dp + 1] = s16(g(sp + 1) + g(sp + b2 - 1));
        d[dp + 2] = s16(g(sp + 1) - g(sp + b2 - 1));
        let mut dd = dp + 3;
        let n = (l - 2) / 2;
        for k in 0..n {
            let (a3, a4) = (g(sp + 2 * k + 2), g(sp + b2 - 2 - 2 * k));
            d[dd] = s16(a3 - a4);
            d[dd + 1] = s16(a3 + a4);
            let (a3, a4) = (g(sp + 2 * k + 3), g(sp + b2 - 3 - 2 * k));
            d[dd + 2] = s16(a3 + a4);
            d[dd + 3] = s16(a3 - a4);
            dd += 4;
        }
        d[dd] = s16(-g(sp + 2 * n + 2));
        sp += b2;
        dp = dd + 1;
        if sp >= 640 {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic frame (random bytes that happen to decode in range).
    const FRAME: &str = "a54dca182530bb1d6d132cded6237b2ed91e3f721fcb1971174494d6493c9d5c3460be31201e69fedaa0eee8b9997f5c7c2999fdafe593253cd654af";

    fn frame() -> Vec<u8> {
        (0..60)
            .map(|i| u8::from_str_radix(&FRAME[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn container_roundtrip_and_probe() {
        let fb = frame_bytes(PLAYER_BITRATE);
        assert_eq!(fb, 60);
        let mut d = SIGNATURE.to_vec();
        d.extend_from_slice(&frame());
        d.extend_from_slice(&frame());
        assert!(VoiceStream::probe(&d));
        let s = VoiceStream::parse(&d).unwrap();
        assert_eq!(s.frames.len(), 2);
        assert_eq!(s.to_bytes(), d);
        let pcm = s.decode().unwrap();
        assert_eq!(pcm.len(), 2 * FRAME_SAMPLES);
        // Regression value from the reference model this decoder was checked against.
        let sum: i64 = pcm[FRAME_SAMPLES..].iter().map(|&v| i64::from(v)).sum();
        assert_eq!(sum, 1107);
        let mut nitro = d.clone();
        nitro[4] = 0xff;
        nitro[5] = 0xfe;
        assert!(!VoiceStream::probe(&nitro));
        assert!(!VoiceStream::probe(&d[..100]));
        // An all-zero frame indexes below the scale table: refused, not guessed.
        let mut z = SIGNATURE.to_vec();
        z.extend_from_slice(&[0; 60]);
        assert!(VoiceStream::parse(&z).is_err());
    }
}
