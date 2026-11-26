//! An LZMA encoder that reproduces the reference encoder of the public-domain LZMA SDK
//! byte for byte.
//!
//! The reference encoder is the one in the LZMA SDK's `LzmaAlone` tools (the C++ coder of
//! the 4.3x/4.4x releases and the Java coder that the SDK has shipped, unchanged in its
//! output, up to 9.20, where the SDK is placed in the public domain): an optimal-parse
//! encoder over a binary-tree match finder (`bt4` or `bt2`), with a 4096-entry optimum
//! window, a cut value of `16 + fast_bytes / 2`, price tables refreshed every 128
//! matches (distances) and 16 aligned distances, and length price tables refreshed per
//! position state after `fast_bytes - 1` uses. [`Params::sdk_default`] are the tools'
//! defaults (`-a2 -d23 -fb128 -mfbt4 -lc3 -lp0 -pb2`).
//!
//! [`encode`] returns the range-coded stream only: no 13-byte LZMA-alone header and no
//! end marker, as the tools write it after the header when the size is known.
//!
//! The port is from the public-domain SDK's Java encoder (`SevenZip.Compression.LZMA.Encoder`,
//! `LZ.BinTree`, `RangeCoder.Encoder`); it was checked against the SDK's own command-line
//! encoders as black-box oracles.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;

/// The binary-tree match finder variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchFinder {
    /// Two-byte direct hash.
    Bt2,
    /// 2-, 3- and 4-byte hashes (the SDK default).
    Bt4,
}

/// Encoder parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Params {
    /// Literal context bits, 0..=8.
    pub lc: u32,
    /// Literal position bits, 0..=4.
    pub lp: u32,
    /// Position bits, 0..=4.
    pub pb: u32,
    /// Dictionary size, 1..=1<<29.
    pub dict_size: u32,
    /// Fast bytes (`-fb`), 5..=273.
    pub fast_bytes: u32,
    pub match_finder: MatchFinder,
}

impl Params {
    /// The SDK tools' defaults: `lc=3 lp=0 pb=2`, 8 MiB dictionary, 128 fast bytes, `bt4`.
    pub const fn sdk_default() -> Self {
        Self {
            lc: 3,
            lp: 0,
            pb: 2,
            dict_size: 1 << 23,
            fast_bytes: 128,
            match_finder: MatchFinder::Bt4,
        }
    }

    /// The parameters with the literal/position bits and dictionary of an LZMA-alone
    /// properties byte and dictionary field, other settings from [`Params::sdk_default`].
    pub fn from_props(props: u8, dict_size: u32) -> Option<Self> {
        if props >= 9 * 5 * 5 {
            return None;
        }
        let p = u32::from(props);
        Self {
            lc: p % 9,
            lp: (p / 9) % 5,
            pb: p / 45,
            dict_size,
            ..Self::sdk_default()
        }
        .checked()
    }

    /// The LZMA-alone properties byte.
    pub fn props_byte(&self) -> u8 {
        ((self.pb * 5 + self.lp) * 9 + self.lc) as u8
    }

    fn checked(self) -> Option<Self> {
        let ok = self.lc <= 8
            && self.lp <= 4
            && self.pb <= 4
            && (1..=1 << 29).contains(&self.dict_size)
            && (5..=MATCH_MAX_LEN).contains(&self.fast_bytes);
        ok.then_some(self)
    }
}

/// Largest input accepted (the reference match finder renormalises its positions near
/// 2^30; inputs stay well below that).
pub const MAX_INPUT: usize = 1 << 29;

/// The range-coded stream for `data` (no header, no end marker), or `None` for invalid
/// parameters or an input over [`MAX_INPUT`].
pub fn encode(data: &[u8], params: &Params) -> Option<Vec<u8>> {
    let params = params.checked()?;
    if data.len() > MAX_INPUT {
        return None;
    }
    let mut e = Encoder::new(data, params);
    e.run();
    Some(e.rc.out)
}

/// A complete LZMA-alone file (13-byte header with the size, stream, no end marker).
pub fn encode_alone(data: &[u8], params: &Params) -> Option<Vec<u8>> {
    let stream = encode(data, params)?;
    let mut v = Vec::with_capacity(13 + stream.len());
    v.push(params.props_byte());
    v.extend_from_slice(&params.dict_size.to_le_bytes());
    v.extend_from_slice(&(data.len() as u64).to_le_bytes());
    v.extend_from_slice(&stream);
    Some(v)
}

// ------------------------------------------------------------------ constants

const NUM_REPS: usize = 4;
const NUM_STATES: usize = 12;
const POS_STATES_BITS_MAX: u32 = 4;
const POS_STATES_MAX: usize = 1 << POS_STATES_BITS_MAX;
const NUM_POS_SLOT_BITS: u32 = 6;
const NUM_LEN_TO_POS_STATES: usize = 4;
const MATCH_MIN_LEN: u32 = 2;
const NUM_ALIGN_BITS: u32 = 4;
const ALIGN_TABLE_SIZE: usize = 1 << NUM_ALIGN_BITS;
const ALIGN_MASK: u32 = ALIGN_TABLE_SIZE as u32 - 1;
const START_POS_MODEL_INDEX: u32 = 4;
const END_POS_MODEL_INDEX: u32 = 14;
const NUM_FULL_DISTANCES: usize = 1 << (END_POS_MODEL_INDEX / 2);
const NUM_LOW_LEN_BITS: u32 = 3;
const NUM_MID_LEN_BITS: u32 = 3;
const NUM_HIGH_LEN_BITS: u32 = 8;
const NUM_LOW_LEN_SYMBOLS: u32 = 1 << NUM_LOW_LEN_BITS;
const NUM_MID_LEN_SYMBOLS: u32 = 1 << NUM_MID_LEN_BITS;
const NUM_LEN_SYMBOLS: usize =
    (NUM_LOW_LEN_SYMBOLS + NUM_MID_LEN_SYMBOLS + (1 << NUM_HIGH_LEN_BITS)) as usize;
const MATCH_MAX_LEN: u32 = MATCH_MIN_LEN + NUM_LEN_SYMBOLS as u32 - 1;
const NUM_OPTS: usize = 1 << 12;
const INFINITY_PRICE: u32 = 0x0FFF_FFFF;

const BIT_MODEL_TOTAL_BITS: u32 = 11;
const BIT_MODEL_TOTAL: u32 = 1 << BIT_MODEL_TOTAL_BITS;
const NUM_MOVE_BITS: u32 = 5;
const NUM_MOVE_REDUCING_BITS: u32 = 2;
const NUM_BIT_PRICE_SHIFT_BITS: u32 = 6;
const PROB_INIT: u16 = (BIT_MODEL_TOTAL / 2) as u16;

fn state_update_char(s: usize) -> usize {
    if s < 4 {
        0
    } else if s < 10 {
        s - 3
    } else {
        s - 6
    }
}
fn state_update_match(s: usize) -> usize {
    if s < 7 {
        7
    } else {
        10
    }
}
fn state_update_rep(s: usize) -> usize {
    if s < 7 {
        8
    } else {
        11
    }
}
fn state_update_short_rep(s: usize) -> usize {
    if s < 7 {
        9
    } else {
        11
    }
}
fn state_is_char(s: usize) -> bool {
    s < 7
}
fn len_to_pos_state(len: u32) -> usize {
    let l = (len - MATCH_MIN_LEN) as usize;
    if l < NUM_LEN_TO_POS_STATES {
        l
    } else {
        NUM_LEN_TO_POS_STATES - 1
    }
}

struct Tables {
    prob_prices: [u32; (BIT_MODEL_TOTAL >> NUM_MOVE_REDUCING_BITS) as usize],
    fast_pos: [u8; 1 << 11],
}

impl Tables {
    fn new() -> Self {
        let mut prob_prices = [0u32; (BIT_MODEL_TOTAL >> NUM_MOVE_REDUCING_BITS) as usize];
        let k = BIT_MODEL_TOTAL_BITS - NUM_MOVE_REDUCING_BITS;
        for i in (0..k).rev() {
            let start = 1u32 << (k - i - 1);
            let end = 1u32 << (k - i);
            for j in start..end {
                prob_prices[j as usize] = (i << NUM_BIT_PRICE_SHIFT_BITS)
                    + (((end - j) << NUM_BIT_PRICE_SHIFT_BITS) >> (k - i - 1));
            }
        }
        let mut fast_pos = [0u8; 1 << 11];
        fast_pos[0] = 0;
        fast_pos[1] = 1;
        let mut c = 2usize;
        for slot in 2u8..22 {
            let n = 1usize << ((slot >> 1) - 1);
            for _ in 0..n {
                fast_pos[c] = slot;
                c += 1;
            }
        }
        Self {
            prob_prices,
            fast_pos,
        }
    }

    #[inline]
    fn price0(&self, p: u16) -> u32 {
        self.prob_prices[(p as u32 >> NUM_MOVE_REDUCING_BITS) as usize]
    }
    #[inline]
    fn price1(&self, p: u16) -> u32 {
        self.prob_prices[((BIT_MODEL_TOTAL - p as u32) >> NUM_MOVE_REDUCING_BITS) as usize]
    }
    #[inline]
    fn price(&self, p: u16, bit: u32) -> u32 {
        if bit == 0 {
            self.price0(p)
        } else {
            self.price1(p)
        }
    }

    fn pos_slot(&self, pos: u32) -> u32 {
        if pos < 1 << 11 {
            u32::from(self.fast_pos[pos as usize])
        } else if pos < 1 << 21 {
            u32::from(self.fast_pos[(pos >> 10) as usize]) + 20
        } else {
            u32::from(self.fast_pos[(pos >> 20) as usize]) + 40
        }
    }

    fn pos_slot2(&self, pos: u32) -> u32 {
        if pos < 1 << 17 {
            u32::from(self.fast_pos[(pos >> 6) as usize]) + 12
        } else if pos < 1 << 27 {
            u32::from(self.fast_pos[(pos >> 16) as usize]) + 32
        } else {
            u32::from(self.fast_pos[(pos >> 26) as usize]) + 52
        }
    }
}

// ------------------------------------------------------------------ range coder

struct RangeEncoder {
    low: u64,
    range: u32,
    cache_size: u32,
    cache: u8,
    out: Vec<u8>,
}

impl RangeEncoder {
    fn new() -> Self {
        Self {
            low: 0,
            range: 0xFFFF_FFFF,
            cache_size: 1,
            cache: 0,
            out: Vec::new(),
        }
    }

    fn shift_low(&mut self) {
        let hi = (self.low >> 32) as u8;
        if hi != 0 || self.low < 0xFF00_0000 {
            let mut temp = self.cache;
            loop {
                self.out.push(temp.wrapping_add(hi));
                temp = 0xFF;
                self.cache_size -= 1;
                if self.cache_size == 0 {
                    break;
                }
            }
            self.cache = ((self.low as u32) >> 24) as u8;
        }
        self.cache_size += 1;
        self.low = (self.low & 0x00FF_FFFF) << 8;
    }

    fn flush(&mut self) {
        for _ in 0..5 {
            self.shift_low();
        }
    }

    fn direct_bits(&mut self, v: u32, n: u32) {
        for i in (0..n).rev() {
            self.range >>= 1;
            if (v >> i) & 1 == 1 {
                self.low += u64::from(self.range);
            }
            if self.range & 0xFF00_0000 == 0 {
                self.range <<= 8;
                self.shift_low();
            }
        }
    }

    #[inline]
    fn bit(&mut self, probs: &mut [u16], index: usize, bit: u32) {
        let prob = u32::from(probs[index]);
        let bound = (self.range >> BIT_MODEL_TOTAL_BITS).wrapping_mul(prob);
        if bit == 0 {
            self.range = bound;
            probs[index] = (prob + ((BIT_MODEL_TOTAL - prob) >> NUM_MOVE_BITS)) as u16;
        } else {
            self.low += u64::from(bound);
            self.range = self.range.wrapping_sub(bound);
            probs[index] = (prob - (prob >> NUM_MOVE_BITS)) as u16;
        }
        if self.range & 0xFF00_0000 == 0 {
            self.range <<= 8;
            self.shift_low();
        }
    }
}

// ------------------------------------------------------------------ bit trees

#[derive(Clone)]
struct BitTree {
    models: Vec<u16>,
    levels: u32,
}

impl BitTree {
    fn new(levels: u32) -> Self {
        Self {
            models: vec![PROB_INIT; 1 << levels],
            levels,
        }
    }

    fn encode(&mut self, rc: &mut RangeEncoder, symbol: u32) {
        let mut m = 1usize;
        for i in (0..self.levels).rev() {
            let bit = (symbol >> i) & 1;
            rc.bit(&mut self.models, m, bit);
            m = (m << 1) | bit as usize;
        }
    }

    fn reverse_encode(&mut self, rc: &mut RangeEncoder, mut symbol: u32) {
        let mut m = 1usize;
        for _ in 0..self.levels {
            let bit = symbol & 1;
            rc.bit(&mut self.models, m, bit);
            m = (m << 1) | bit as usize;
            symbol >>= 1;
        }
    }

    fn price(&self, t: &Tables, symbol: u32) -> u32 {
        let mut price = 0;
        let mut m = 1usize;
        for i in (0..self.levels).rev() {
            let bit = (symbol >> i) & 1;
            price += t.price(self.models[m], bit);
            m = (m << 1) + bit as usize;
        }
        price
    }

    fn reverse_price(&self, t: &Tables, symbol: u32) -> u32 {
        reverse_price(&self.models, 0, self.levels, symbol, t)
    }
}

fn reverse_price(models: &[u16], start: u32, levels: u32, mut symbol: u32, t: &Tables) -> u32 {
    let mut price = 0;
    let mut m = 1usize;
    for _ in 0..levels {
        let bit = symbol & 1;
        symbol >>= 1;
        price += t.price(models[start.wrapping_add(m as u32) as usize], bit);
        m = (m << 1) | bit as usize;
    }
    price
}

fn reverse_encode(
    models: &mut [u16],
    start: u32,
    rc: &mut RangeEncoder,
    levels: u32,
    mut symbol: u32,
) {
    let mut m = 1usize;
    for _ in 0..levels {
        let bit = symbol & 1;
        rc.bit(models, start.wrapping_add(m as u32) as usize, bit);
        m = (m << 1) | bit as usize;
        symbol >>= 1;
    }
}

// ------------------------------------------------------------------ literal coder

struct Literals {
    coders: Vec<u16>, // 0x300 per state
    pos_mask: u32,
    prev_bits: u32,
}

impl Literals {
    fn new(lp: u32, lc: u32) -> Self {
        Self {
            coders: vec![PROB_INIT; 0x300 << (lp + lc)],
            pos_mask: (1 << lp) - 1,
            prev_bits: lc,
        }
    }

    fn base(&self, pos: u32, prev: u8) -> usize {
        ((((pos & self.pos_mask) << self.prev_bits) + (u32::from(prev) >> (8 - self.prev_bits)))
            as usize)
            * 0x300
    }

    fn encode(&mut self, rc: &mut RangeEncoder, base: usize, symbol: u8) {
        let probs = &mut self.coders[base..base + 0x300];
        let mut context = 1usize;
        for i in (0..8).rev() {
            let bit = u32::from((symbol >> i) & 1);
            rc.bit(probs, context, bit);
            context = (context << 1) | bit as usize;
        }
    }

    fn encode_matched(&mut self, rc: &mut RangeEncoder, base: usize, match_byte: u8, symbol: u8) {
        let probs = &mut self.coders[base..base + 0x300];
        let mut context = 1usize;
        let mut same = true;
        for i in (0..8).rev() {
            let bit = u32::from((symbol >> i) & 1);
            let mut state = context;
            if same {
                let mb = u32::from((match_byte >> i) & 1);
                state += ((1 + mb) << 8) as usize;
                same = mb == bit;
            }
            rc.bit(probs, state, bit);
            context = (context << 1) | bit as usize;
        }
    }

    fn price(&self, t: &Tables, base: usize, match_mode: bool, match_byte: u8, symbol: u8) -> u32 {
        let probs = &self.coders[base..base + 0x300];
        let mut price = 0;
        let mut context = 1usize;
        let mut i: i32 = 7;
        if match_mode {
            while i >= 0 {
                let mb = u32::from((match_byte >> i) & 1);
                let bit = u32::from((symbol >> i) & 1);
                price += t.price(probs[((1 + mb) << 8) as usize + context], bit);
                context = (context << 1) | bit as usize;
                if mb != bit {
                    i -= 1;
                    break;
                }
                i -= 1;
            }
        }
        while i >= 0 {
            let bit = u32::from((symbol >> i) & 1);
            price += t.price(probs[context], bit);
            context = (context << 1) | bit as usize;
            i -= 1;
        }
        price
    }
}

// ------------------------------------------------------------------ length coder

struct LenEncoder {
    choice: [u16; 2],
    low: Vec<BitTree>,
    mid: Vec<BitTree>,
    high: BitTree,
    prices: Vec<u32>,
    table_size: u32,
    counters: [u32; POS_STATES_MAX],
}

impl LenEncoder {
    fn new(table_size: u32) -> Self {
        Self {
            choice: [PROB_INIT; 2],
            low: vec![BitTree::new(NUM_LOW_LEN_BITS); POS_STATES_MAX],
            mid: vec![BitTree::new(NUM_MID_LEN_BITS); POS_STATES_MAX],
            high: BitTree::new(NUM_HIGH_LEN_BITS),
            prices: vec![0; NUM_LEN_SYMBOLS << POS_STATES_BITS_MAX],
            table_size,
            counters: [0; POS_STATES_MAX],
        }
    }

    fn encode_raw(&mut self, rc: &mut RangeEncoder, mut symbol: u32, pos_state: usize) {
        if symbol < NUM_LOW_LEN_SYMBOLS {
            rc.bit(&mut self.choice, 0, 0);
            self.low[pos_state].encode(rc, symbol);
        } else {
            symbol -= NUM_LOW_LEN_SYMBOLS;
            rc.bit(&mut self.choice, 0, 1);
            if symbol < NUM_MID_LEN_SYMBOLS {
                rc.bit(&mut self.choice, 1, 0);
                self.mid[pos_state].encode(rc, symbol);
            } else {
                rc.bit(&mut self.choice, 1, 1);
                self.high.encode(rc, symbol - NUM_MID_LEN_SYMBOLS);
            }
        }
    }

    fn encode(&mut self, t: &Tables, rc: &mut RangeEncoder, symbol: u32, pos_state: usize) {
        self.encode_raw(rc, symbol, pos_state);
        self.counters[pos_state] -= 1;
        if self.counters[pos_state] == 0 {
            self.update_table(t, pos_state);
        }
    }

    fn update_table(&mut self, t: &Tables, pos_state: usize) {
        let a0 = t.price0(self.choice[0]);
        let a1 = t.price1(self.choice[0]);
        let b0 = a1 + t.price0(self.choice[1]);
        let b1 = a1 + t.price1(self.choice[1]);
        let st = pos_state * NUM_LEN_SYMBOLS;
        let n = self.table_size;
        for i in 0..n {
            self.prices[st + i as usize] = if i < NUM_LOW_LEN_SYMBOLS {
                a0 + self.low[pos_state].price(t, i)
            } else if i < NUM_LOW_LEN_SYMBOLS + NUM_MID_LEN_SYMBOLS {
                b0 + self.mid[pos_state].price(t, i - NUM_LOW_LEN_SYMBOLS)
            } else {
                b1 + self
                    .high
                    .price(t, i - NUM_LOW_LEN_SYMBOLS - NUM_MID_LEN_SYMBOLS)
            };
        }
        self.counters[pos_state] = n;
    }

    #[inline]
    fn price(&self, symbol: u32, pos_state: usize) -> u32 {
        self.prices[pos_state * NUM_LEN_SYMBOLS + symbol as usize]
    }
}

// ------------------------------------------------------------------ match finder

/// The binary-tree match finder. Positions are the reference's: the first input byte
/// is position 1 (0 marks an empty hash slot).
struct BinTree<'a> {
    data: &'a [u8],
    pos: u32,
    stream_pos: u32,
    cyc_pos: u32,
    cyc_size: u32,
    match_max_len: u32,
    son: Vec<u32>,
    hash: Vec<u32>,
    cut_value: u32,
    hash_mask: u32,
    hash_array: bool,
    direct_bytes: u32,
    min_match_check: u32,
    fix_hash_size: usize,
}

const HASH2_SIZE: usize = 1 << 10;
const HASH3_SIZE: usize = 1 << 16;
const BT2_HASH_SIZE: usize = 1 << 16;
const HASH3_OFFSET: usize = HASH2_SIZE;

impl<'a> BinTree<'a> {
    fn new(data: &'a [u8], mf: MatchFinder, history: u32, match_max_len: u32) -> Self {
        let hash_array = mf == MatchFinder::Bt4;
        let (direct_bytes, min_match_check, fix_hash_size) = if hash_array {
            (0, 4, HASH2_SIZE + HASH3_SIZE)
        } else {
            (2, 3, 0)
        };
        let cyc_size = history + 1;
        let (hash_mask, hs) = if hash_array {
            let mut hs = history - 1;
            hs |= hs >> 1;
            hs |= hs >> 2;
            hs |= hs >> 4;
            hs |= hs >> 8;
            hs >>= 1;
            hs |= 0xFFFF;
            if hs > 1 << 24 {
                hs >>= 1;
            }
            (hs, hs as usize + 1 + fix_hash_size)
        } else {
            (0, BT2_HASH_SIZE)
        };
        // The tree never wraps for an input shorter than the cyclic buffer.
        let son_len = 2 * core::cmp::min(cyc_size as usize, data.len() + 2);
        // Init: positions start at 1.
        Self {
            data,
            pos: 1,
            stream_pos: data.len() as u32 + 1,
            cyc_pos: 0,
            cyc_size,
            match_max_len,
            son: vec![0; son_len],
            hash: vec![0; hs],
            cut_value: 16 + (match_max_len >> 1),
            hash_mask,
            hash_array,
            direct_bytes,
            min_match_check,
            fix_hash_size,
        }
    }

    #[inline]
    fn b(&self, p: u32) -> u8 {
        // Buffer position p holds input byte p - 1.
        self.data
            .get((p as usize).wrapping_sub(1))
            .copied()
            .unwrap_or(0)
    }

    #[inline]
    fn index_byte(&self, index: i64) -> u8 {
        let p = i64::from(self.pos) + index;
        if p < 1 {
            return 0;
        }
        self.b(p as u32)
    }

    fn match_len(&self, index: i64, distance: u32, limit: i64) -> u32 {
        let start = i64::from(self.pos) + index;
        let mut limit = limit;
        if start + limit > i64::from(self.stream_pos) {
            limit = i64::from(self.stream_pos) - start;
        }
        let back = i64::from(distance) + 1;
        let mut i = 0i64;
        while i < limit {
            let a = start + i;
            let c = a - back;
            if c < 1 || self.b(a as u32) != self.b(c as u32) {
                break;
            }
            i += 1;
        }
        i as u32
    }

    fn available(&self) -> u32 {
        self.stream_pos - self.pos
    }

    fn move_pos(&mut self) {
        self.cyc_pos += 1;
        if self.cyc_pos >= self.cyc_size {
            self.cyc_pos = 0;
        }
        self.pos += 1;
    }

    fn hashes(&self, cur: u32) -> (usize, usize, usize) {
        if self.hash_array {
            let mut temp = CRC_TABLE[self.b(cur) as usize] ^ u32::from(self.b(cur + 1));
            let h2 = (temp as usize) & (HASH2_SIZE - 1);
            temp ^= u32::from(self.b(cur + 2)) << 8;
            let h3 = (temp as usize) & (HASH3_SIZE - 1);
            let hv = (temp ^ (CRC_TABLE[self.b(cur + 3) as usize] << 5)) & self.hash_mask;
            (h2, h3, hv as usize)
        } else {
            (
                0,
                0,
                (u32::from(self.b(cur)) ^ (u32::from(self.b(cur + 1)) << 8)) as usize,
            )
        }
    }

    fn cyclic_pos(&self, delta: u32) -> usize {
        (if delta <= self.cyc_pos {
            self.cyc_pos - delta
        } else {
            self.cyc_pos + self.cyc_size - delta
        } as usize)
            << 1
    }

    /// Fills `distances` with (length, distance - 1) pairs of growing length; returns
    /// the number of entries written.
    fn get_matches(&mut self, distances: &mut [u32]) -> usize {
        let len_limit;
        if self.pos + self.match_max_len <= self.stream_pos {
            len_limit = self.match_max_len;
        } else {
            len_limit = self.stream_pos - self.pos;
            if len_limit < self.min_match_check {
                self.move_pos();
                return 0;
            }
        }
        let mut offset = 0usize;
        let match_min_pos = self.pos.saturating_sub(self.cyc_size);
        let cur = self.pos;
        let mut max_len = 1u32;
        let (h2, h3, hv) = self.hashes(cur);
        let mut cur_match = self.hash[self.fix_hash_size + hv];
        if self.hash_array {
            let mut cur_match2 = self.hash[h2];
            let cur_match3 = self.hash[HASH3_OFFSET + h3];
            self.hash[h2] = self.pos;
            self.hash[HASH3_OFFSET + h3] = self.pos;
            if cur_match2 > match_min_pos && self.b(cur_match2) == self.b(cur) {
                max_len = 2;
                distances[offset] = 2;
                distances[offset + 1] = self.pos - cur_match2 - 1;
                offset += 2;
            }
            if cur_match3 > match_min_pos && self.b(cur_match3) == self.b(cur) {
                if cur_match3 == cur_match2 {
                    offset -= 2;
                }
                max_len = 3;
                distances[offset] = 3;
                distances[offset + 1] = self.pos - cur_match3 - 1;
                offset += 2;
                cur_match2 = cur_match3;
            }
            if offset != 0 && cur_match2 == cur_match {
                offset -= 2;
                max_len = 1;
            }
        }
        self.hash[self.fix_hash_size + hv] = self.pos;

        let mut ptr0 = ((self.cyc_pos as usize) << 1) + 1;
        let mut ptr1 = (self.cyc_pos as usize) << 1;
        let mut len0 = self.direct_bytes;
        let mut len1 = self.direct_bytes;

        if self.direct_bytes != 0
            && cur_match > match_min_pos
            && self.b(cur_match + self.direct_bytes) != self.b(cur + self.direct_bytes)
        {
            max_len = self.direct_bytes;
            distances[offset] = max_len;
            distances[offset + 1] = self.pos - cur_match - 1;
            offset += 2;
        }

        let mut count = self.cut_value;
        loop {
            if cur_match <= match_min_pos || count == 0 {
                self.son[ptr0] = 0;
                self.son[ptr1] = 0;
                break;
            }
            count -= 1;
            let delta = self.pos - cur_match;
            let cp = self.cyclic_pos(delta);
            let mut len = core::cmp::min(len0, len1);
            if self.b(cur_match + len) == self.b(cur + len) {
                loop {
                    len += 1;
                    if len == len_limit || self.b(cur_match + len) != self.b(cur + len) {
                        break;
                    }
                }
                if max_len < len {
                    max_len = len;
                    distances[offset] = len;
                    distances[offset + 1] = delta - 1;
                    offset += 2;
                    if len == len_limit {
                        self.son[ptr1] = self.son[cp];
                        self.son[ptr0] = self.son[cp + 1];
                        break;
                    }
                }
            }
            if self.b(cur_match + len) < self.b(cur + len) {
                self.son[ptr1] = cur_match;
                ptr1 = cp + 1;
                cur_match = self.son[ptr1];
                len1 = len;
            } else {
                self.son[ptr0] = cur_match;
                ptr0 = cp;
                cur_match = self.son[ptr0];
                len0 = len;
            }
        }
        self.move_pos();
        offset
    }

    fn skip(&mut self, mut num: u32) {
        loop {
            'one: {
                let len_limit;
                if self.pos + self.match_max_len <= self.stream_pos {
                    len_limit = self.match_max_len;
                } else {
                    len_limit = self.stream_pos - self.pos;
                    if len_limit < self.min_match_check {
                        self.move_pos();
                        break 'one;
                    }
                }
                let match_min_pos = self.pos.saturating_sub(self.cyc_size);
                let cur = self.pos;
                let (h2, h3, hv) = self.hashes(cur);
                if self.hash_array {
                    self.hash[h2] = self.pos;
                    self.hash[HASH3_OFFSET + h3] = self.pos;
                }
                let mut cur_match = self.hash[self.fix_hash_size + hv];
                self.hash[self.fix_hash_size + hv] = self.pos;
                let mut ptr0 = ((self.cyc_pos as usize) << 1) + 1;
                let mut ptr1 = (self.cyc_pos as usize) << 1;
                let mut len0 = self.direct_bytes;
                let mut len1 = self.direct_bytes;
                let mut count = self.cut_value;
                loop {
                    if cur_match <= match_min_pos || count == 0 {
                        self.son[ptr0] = 0;
                        self.son[ptr1] = 0;
                        break;
                    }
                    count -= 1;
                    let delta = self.pos - cur_match;
                    let cp = self.cyclic_pos(delta);
                    let mut len = core::cmp::min(len0, len1);
                    if self.b(cur_match + len) == self.b(cur + len) {
                        loop {
                            len += 1;
                            if len == len_limit || self.b(cur_match + len) != self.b(cur + len) {
                                break;
                            }
                        }
                        if len == len_limit {
                            self.son[ptr1] = self.son[cp];
                            self.son[ptr0] = self.son[cp + 1];
                            break;
                        }
                    }
                    if self.b(cur_match + len) < self.b(cur + len) {
                        self.son[ptr1] = cur_match;
                        ptr1 = cp + 1;
                        cur_match = self.son[ptr1];
                        len1 = len;
                    } else {
                        self.son[ptr0] = cur_match;
                        ptr0 = cp;
                        cur_match = self.son[ptr0];
                        len0 = len;
                    }
                }
                self.move_pos();
            }
            num -= 1;
            if num == 0 {
                break;
            }
        }
    }
}

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut r = i as u32;
        let mut j = 0;
        while j < 8 {
            r = if r & 1 != 0 {
                (r >> 1) ^ 0xEDB8_8320
            } else {
                r >> 1
            };
            j += 1;
        }
        t[i] = r;
        i += 1;
    }
    t
};

// ------------------------------------------------------------------ encoder

#[derive(Clone, Copy, Default)]
struct Optimal {
    state: usize,
    prev1_is_char: bool,
    prev2: bool,
    pos_prev2: u32,
    back_prev2: i32,
    price: u32,
    pos_prev: u32,
    back_prev: i32,
    backs: [u32; NUM_REPS],
}

impl Optimal {
    fn make_as_char(&mut self) {
        self.back_prev = -1;
        self.prev1_is_char = false;
    }
    fn make_as_short_rep(&mut self) {
        self.back_prev = 0;
        self.prev1_is_char = false;
    }
    fn is_short_rep(&self) -> bool {
        self.back_prev == 0
    }
}

struct Encoder<'a> {
    t: Tables,
    mf: BinTree<'a>,
    rc: RangeEncoder,
    state: usize,
    previous_byte: u8,
    rep_distances: [u32; NUM_REPS],

    optimum: Vec<Optimal>,
    is_match: [u16; NUM_STATES << POS_STATES_BITS_MAX],
    is_rep: [u16; NUM_STATES],
    is_rep_g0: [u16; NUM_STATES],
    is_rep_g1: [u16; NUM_STATES],
    is_rep_g2: [u16; NUM_STATES],
    is_rep0_long: [u16; NUM_STATES << POS_STATES_BITS_MAX],
    pos_slot_encoder: Vec<BitTree>,
    pos_encoders: [u16; NUM_FULL_DISTANCES - END_POS_MODEL_INDEX as usize],
    pos_align_encoder: BitTree,
    len_encoder: LenEncoder,
    rep_match_len_encoder: LenEncoder,
    literals: Literals,

    match_distances: [u32; MATCH_MAX_LEN as usize * 2 + 2],
    num_fast_bytes: u32,
    longest_match_length: u32,
    num_distance_pairs: usize,
    additional_offset: u32,
    optimum_end_index: u32,
    optimum_current_index: u32,
    longest_match_was_found: bool,

    pos_slot_prices: [u32; 1 << (NUM_POS_SLOT_BITS + 2)],
    distances_prices: [u32; NUM_FULL_DISTANCES << 2],
    align_prices: [u32; ALIGN_TABLE_SIZE],
    align_price_count: u32,
    match_price_count: u32,
    dist_table_size: u32,
    pos_state_mask: u32,

    reps: [u32; NUM_REPS],
    rep_lens: [u32; NUM_REPS],
    back_res: i32,
    now_pos: u64,
}

impl<'a> Encoder<'a> {
    fn new(data: &'a [u8], p: Params) -> Self {
        let mut dic_log = 0u32;
        while p.dict_size > (1u32 << dic_log) {
            dic_log += 1;
        }
        let table = p.fast_bytes + 1 - MATCH_MIN_LEN;
        let mut e = Self {
            t: Tables::new(),
            mf: BinTree::new(data, p.match_finder, p.dict_size, p.fast_bytes),
            rc: RangeEncoder::new(),
            state: 0,
            previous_byte: 0,
            rep_distances: [0; NUM_REPS],
            optimum: vec![Optimal::default(); NUM_OPTS],
            is_match: [PROB_INIT; NUM_STATES << POS_STATES_BITS_MAX],
            is_rep: [PROB_INIT; NUM_STATES],
            is_rep_g0: [PROB_INIT; NUM_STATES],
            is_rep_g1: [PROB_INIT; NUM_STATES],
            is_rep_g2: [PROB_INIT; NUM_STATES],
            is_rep0_long: [PROB_INIT; NUM_STATES << POS_STATES_BITS_MAX],
            pos_slot_encoder: vec![BitTree::new(NUM_POS_SLOT_BITS); NUM_LEN_TO_POS_STATES],
            pos_encoders: [PROB_INIT; NUM_FULL_DISTANCES - END_POS_MODEL_INDEX as usize],
            pos_align_encoder: BitTree::new(NUM_ALIGN_BITS),
            len_encoder: LenEncoder::new(table),
            rep_match_len_encoder: LenEncoder::new(table),
            literals: Literals::new(p.lp, p.lc),
            match_distances: [0; MATCH_MAX_LEN as usize * 2 + 2],
            num_fast_bytes: p.fast_bytes,
            longest_match_length: 0,
            num_distance_pairs: 0,
            additional_offset: 0,
            optimum_end_index: 0,
            optimum_current_index: 0,
            longest_match_was_found: false,
            pos_slot_prices: [0; 1 << (NUM_POS_SLOT_BITS + 2)],
            distances_prices: [0; NUM_FULL_DISTANCES << 2],
            align_prices: [0; ALIGN_TABLE_SIZE],
            align_price_count: 0,
            match_price_count: 0,
            dist_table_size: dic_log * 2,
            pos_state_mask: (1 << p.pb) - 1,
            reps: [0; NUM_REPS],
            rep_lens: [0; NUM_REPS],
            back_res: 0,
            now_pos: 0,
        };
        e.fill_distances_prices();
        e.fill_align_prices();
        let n = 1usize << p.pb;
        for ps in 0..n {
            e.len_encoder.update_table(&e.t, ps);
            e.rep_match_len_encoder.update_table(&e.t, ps);
        }
        e
    }

    fn read_match_distances(&mut self) -> u32 {
        let mut len_res = 0;
        self.num_distance_pairs = self.mf.get_matches(&mut self.match_distances);
        if self.num_distance_pairs > 0 {
            len_res = self.match_distances[self.num_distance_pairs - 2];
            if len_res == self.num_fast_bytes {
                len_res += self.mf.match_len(
                    i64::from(len_res) - 1,
                    self.match_distances[self.num_distance_pairs - 1],
                    i64::from(MATCH_MAX_LEN - len_res),
                );
            }
        }
        self.additional_offset += 1;
        len_res
    }

    fn move_pos(&mut self, num: u32) {
        if num > 0 {
            self.mf.skip(num);
            self.additional_offset += num;
        }
    }

    fn rep_len1_price(&self, state: usize, pos_state: usize) -> u32 {
        self.t.price0(self.is_rep_g0[state])
            + self
                .t
                .price0(self.is_rep0_long[(state << POS_STATES_BITS_MAX) + pos_state])
    }

    fn pure_rep_price(&self, rep_index: usize, state: usize, pos_state: usize) -> u32 {
        if rep_index == 0 {
            self.t.price0(self.is_rep_g0[state])
                + self
                    .t
                    .price1(self.is_rep0_long[(state << POS_STATES_BITS_MAX) + pos_state])
        } else {
            let mut price = self.t.price1(self.is_rep_g0[state]);
            if rep_index == 1 {
                price += self.t.price0(self.is_rep_g1[state]);
            } else {
                price += self.t.price1(self.is_rep_g1[state]);
                price += self.t.price(self.is_rep_g2[state], rep_index as u32 - 2);
            }
            price
        }
    }

    fn rep_price(&self, rep_index: usize, len: u32, state: usize, pos_state: usize) -> u32 {
        self.rep_match_len_encoder
            .price(len - MATCH_MIN_LEN, pos_state)
            + self.pure_rep_price(rep_index, state, pos_state)
    }

    fn pos_len_price(&self, pos: u32, len: u32, pos_state: usize) -> u32 {
        let lps = len_to_pos_state(len);
        let price = if (pos as usize) < NUM_FULL_DISTANCES {
            self.distances_prices[lps * NUM_FULL_DISTANCES + pos as usize]
        } else {
            self.pos_slot_prices[(lps << NUM_POS_SLOT_BITS) + self.t.pos_slot2(pos) as usize]
                + self.align_prices[(pos & ALIGN_MASK) as usize]
        };
        price + self.len_encoder.price(len - MATCH_MIN_LEN, pos_state)
    }

    fn backward(&mut self, mut cur: u32) -> u32 {
        self.optimum_end_index = cur;
        let mut pos_mem = self.optimum[cur as usize].pos_prev;
        let mut back_mem = self.optimum[cur as usize].back_prev;
        loop {
            if self.optimum[cur as usize].prev1_is_char {
                let o = self.optimum[cur as usize];
                self.optimum[pos_mem as usize].make_as_char();
                self.optimum[pos_mem as usize].pos_prev = pos_mem - 1;
                if o.prev2 {
                    let p = &mut self.optimum[pos_mem as usize - 1];
                    p.prev1_is_char = false;
                    p.pos_prev = o.pos_prev2;
                    p.back_prev = o.back_prev2;
                }
            }
            let pos_prev = pos_mem;
            let back_cur = back_mem;
            back_mem = self.optimum[pos_prev as usize].back_prev;
            pos_mem = self.optimum[pos_prev as usize].pos_prev;
            self.optimum[pos_prev as usize].back_prev = back_cur;
            self.optimum[pos_prev as usize].pos_prev = cur;
            cur = pos_prev;
            if cur == 0 {
                break;
            }
        }
        self.back_res = self.optimum[0].back_prev;
        self.optimum_current_index = self.optimum[0].pos_prev;
        self.optimum_current_index
    }

    fn lit_base(&self, position: u32, prev: u8) -> usize {
        self.literals.base(position, prev)
    }

    #[allow(clippy::cognitive_complexity)]
    fn get_optimum(&mut self, mut position: u32) -> u32 {
        if self.optimum_end_index != self.optimum_current_index {
            let o = self.optimum[self.optimum_current_index as usize];
            let len_res = o.pos_prev - self.optimum_current_index;
            self.back_res = o.back_prev;
            self.optimum_current_index = o.pos_prev;
            return len_res;
        }
        self.optimum_current_index = 0;
        self.optimum_end_index = 0;

        let len_main;
        if !self.longest_match_was_found {
            len_main = self.read_match_distances();
        } else {
            len_main = self.longest_match_length;
            self.longest_match_was_found = false;
        }
        let mut num_distance_pairs = self.num_distance_pairs;

        let mut num_available = self.mf.available() + 1;
        if num_available < 2 {
            self.back_res = -1;
            return 1;
        }
        if num_available > MATCH_MAX_LEN {
            num_available = MATCH_MAX_LEN;
        }
        let _ = num_available;

        let mut rep_max_index = 0usize;
        for i in 0..NUM_REPS {
            self.reps[i] = self.rep_distances[i];
            self.rep_lens[i] = self
                .mf
                .match_len(-1, self.reps[i], i64::from(MATCH_MAX_LEN));
            if self.rep_lens[i] > self.rep_lens[rep_max_index] {
                rep_max_index = i;
            }
        }
        if self.rep_lens[rep_max_index] >= self.num_fast_bytes {
            self.back_res = rep_max_index as i32;
            let len_res = self.rep_lens[rep_max_index];
            self.move_pos(len_res - 1);
            return len_res;
        }
        if len_main >= self.num_fast_bytes {
            self.back_res = (self.match_distances[num_distance_pairs - 1] + NUM_REPS as u32) as i32;
            self.move_pos(len_main - 1);
            return len_main;
        }

        let mut current_byte = self.mf.index_byte(-1);
        let mut match_byte = self.mf.index_byte(-i64::from(self.rep_distances[0]) - 2);

        if len_main < 2 && current_byte != match_byte && self.rep_lens[rep_max_index] < 2 {
            self.back_res = -1;
            return 1;
        }

        self.optimum[0].state = self.state;
        let mut pos_state = (position & self.pos_state_mask) as usize;
        let state = self.state;

        let base = self.lit_base(position, self.previous_byte);
        self.optimum[1].price = self
            .t
            .price0(self.is_match[(state << POS_STATES_BITS_MAX) + pos_state])
            + self.literals.price(
                &self.t,
                base,
                !state_is_char(state),
                match_byte,
                current_byte,
            );
        self.optimum[1].make_as_char();

        let mut match_price = self
            .t
            .price1(self.is_match[(state << POS_STATES_BITS_MAX) + pos_state]);
        let mut rep_match_price = match_price + self.t.price1(self.is_rep[state]);

        if match_byte == current_byte {
            let short_rep_price = rep_match_price + self.rep_len1_price(state, pos_state);
            if short_rep_price < self.optimum[1].price {
                self.optimum[1].price = short_rep_price;
                self.optimum[1].make_as_short_rep();
            }
        }

        let mut len_end = if len_main >= self.rep_lens[rep_max_index] {
            len_main
        } else {
            self.rep_lens[rep_max_index]
        };

        if len_end < 2 {
            self.back_res = self.optimum[1].back_prev;
            return 1;
        }

        self.optimum[1].pos_prev = 0;
        self.optimum[0].backs = self.reps;

        let mut len = len_end;
        loop {
            self.optimum[len as usize].price = INFINITY_PRICE;
            len -= 1;
            if len < 2 {
                break;
            }
        }

        for i in 0..NUM_REPS {
            let mut rep_len = self.rep_lens[i];
            if rep_len < 2 {
                continue;
            }
            let price = rep_match_price + self.pure_rep_price(i, state, pos_state);
            loop {
                let cur_and_len_price =
                    price + self.rep_match_len_encoder.price(rep_len - 2, pos_state);
                let o = &mut self.optimum[rep_len as usize];
                if cur_and_len_price < o.price {
                    o.price = cur_and_len_price;
                    o.pos_prev = 0;
                    o.back_prev = i as i32;
                    o.prev1_is_char = false;
                }
                rep_len -= 1;
                if rep_len < 2 {
                    break;
                }
            }
        }

        let mut normal_match_price = match_price + self.t.price0(self.is_rep[state]);

        len = if self.rep_lens[0] >= 2 {
            self.rep_lens[0] + 1
        } else {
            2
        };
        if len <= len_main {
            let mut offs = 0usize;
            while len > self.match_distances[offs] {
                offs += 2;
            }
            loop {
                let distance = self.match_distances[offs + 1];
                let cur_and_len_price =
                    normal_match_price + self.pos_len_price(distance, len, pos_state);
                let o = &mut self.optimum[len as usize];
                if cur_and_len_price < o.price {
                    o.price = cur_and_len_price;
                    o.pos_prev = 0;
                    o.back_prev = (distance + NUM_REPS as u32) as i32;
                    o.prev1_is_char = false;
                }
                if len == self.match_distances[offs] {
                    offs += 2;
                    if offs == num_distance_pairs {
                        break;
                    }
                }
                len += 1;
            }
        }

        let mut cur: u32 = 0;
        loop {
            cur += 1;
            if cur == len_end {
                return self.backward(cur);
            }
            let mut new_len = self.read_match_distances();
            num_distance_pairs = self.num_distance_pairs;
            if new_len >= self.num_fast_bytes {
                self.longest_match_length = new_len;
                self.longest_match_was_found = true;
                return self.backward(cur);
            }
            position += 1;
            let oc = self.optimum[cur as usize];
            let mut pos_prev = oc.pos_prev;
            let mut state;
            if oc.prev1_is_char {
                pos_prev -= 1;
                if oc.prev2 {
                    state = self.optimum[oc.pos_prev2 as usize].state;
                    if oc.back_prev2 < NUM_REPS as i32 {
                        state = state_update_rep(state);
                    } else {
                        state = state_update_match(state);
                    }
                } else {
                    state = self.optimum[pos_prev as usize].state;
                }
                state = state_update_char(state);
            } else {
                state = self.optimum[pos_prev as usize].state;
            }
            if pos_prev == cur - 1 {
                if oc.is_short_rep() {
                    state = state_update_short_rep(state);
                } else {
                    state = state_update_char(state);
                }
            } else {
                let pos;
                if oc.prev1_is_char && oc.prev2 {
                    pos_prev = oc.pos_prev2;
                    pos = oc.back_prev2;
                    state = state_update_rep(state);
                } else {
                    pos = oc.back_prev;
                    if pos < NUM_REPS as i32 {
                        state = state_update_rep(state);
                    } else {
                        state = state_update_match(state);
                    }
                }
                let b = self.optimum[pos_prev as usize].backs;
                if pos < NUM_REPS as i32 {
                    self.reps = match pos {
                        0 => [b[0], b[1], b[2], b[3]],
                        1 => [b[1], b[0], b[2], b[3]],
                        2 => [b[2], b[0], b[1], b[3]],
                        _ => [b[3], b[0], b[1], b[2]],
                    };
                } else {
                    self.reps = [pos as u32 - NUM_REPS as u32, b[0], b[1], b[2]];
                }
            }
            self.optimum[cur as usize].state = state;
            self.optimum[cur as usize].backs = self.reps;
            let cur_price = self.optimum[cur as usize].price;

            current_byte = self.mf.index_byte(-1);
            match_byte = self.mf.index_byte(-i64::from(self.reps[0]) - 2);
            pos_state = (position & self.pos_state_mask) as usize;

            let base = self.lit_base(position, self.mf.index_byte(-2));
            let cur_and1_price = cur_price
                + self
                    .t
                    .price0(self.is_match[(state << POS_STATES_BITS_MAX) + pos_state])
                + self.literals.price(
                    &self.t,
                    base,
                    !state_is_char(state),
                    match_byte,
                    current_byte,
                );

            let next = cur as usize + 1;
            let mut next_is_char = false;
            if cur_and1_price < self.optimum[next].price {
                let o = &mut self.optimum[next];
                o.price = cur_and1_price;
                o.pos_prev = cur;
                o.make_as_char();
                next_is_char = true;
            }

            match_price = cur_price
                + self
                    .t
                    .price1(self.is_match[(state << POS_STATES_BITS_MAX) + pos_state]);
            rep_match_price = match_price + self.t.price1(self.is_rep[state]);

            if match_byte == current_byte
                && !(self.optimum[next].pos_prev < cur && self.optimum[next].back_prev == 0)
            {
                let short_rep_price = rep_match_price + self.rep_len1_price(state, pos_state);
                if short_rep_price <= self.optimum[next].price {
                    let o = &mut self.optimum[next];
                    o.price = short_rep_price;
                    o.pos_prev = cur;
                    o.make_as_short_rep();
                    next_is_char = true;
                }
            }

            let mut num_available_full = self.mf.available() + 1;
            num_available_full = core::cmp::min(NUM_OPTS as u32 - 1 - cur, num_available_full);
            let mut num_available = num_available_full;

            if num_available < 2 {
                continue;
            }
            if num_available > self.num_fast_bytes {
                num_available = self.num_fast_bytes;
            }
            if !next_is_char && match_byte != current_byte {
                // Literal + rep0.
                let t = core::cmp::min(num_available_full - 1, self.num_fast_bytes);
                let len_test2 = self.mf.match_len(0, self.reps[0], i64::from(t));
                if len_test2 >= 2 {
                    let state2 = state_update_char(state);
                    let pos_state_next = ((position + 1) & self.pos_state_mask) as usize;
                    let next_rep_match_price = cur_and1_price
                        + self.t.price1(
                            self.is_match[(state2 << POS_STATES_BITS_MAX) + pos_state_next],
                        )
                        + self.t.price1(self.is_rep[state2]);
                    let offset = cur + 1 + len_test2;
                    while len_end < offset {
                        len_end += 1;
                        self.optimum[len_end as usize].price = INFINITY_PRICE;
                    }
                    let cur_and_len_price =
                        next_rep_match_price + self.rep_price(0, len_test2, state2, pos_state_next);
                    let o = &mut self.optimum[offset as usize];
                    if cur_and_len_price < o.price {
                        o.price = cur_and_len_price;
                        o.pos_prev = cur + 1;
                        o.back_prev = 0;
                        o.prev1_is_char = true;
                        o.prev2 = false;
                    }
                }
            }

            let mut start_len = 2u32;

            for rep_index in 0..NUM_REPS {
                let mut len_test =
                    self.mf
                        .match_len(-1, self.reps[rep_index], i64::from(num_available));
                if len_test < 2 {
                    continue;
                }
                let len_test_temp = len_test;
                loop {
                    while len_end < cur + len_test {
                        len_end += 1;
                        self.optimum[len_end as usize].price = INFINITY_PRICE;
                    }
                    let cur_and_len_price =
                        rep_match_price + self.rep_price(rep_index, len_test, state, pos_state);
                    let o = &mut self.optimum[(cur + len_test) as usize];
                    if cur_and_len_price < o.price {
                        o.price = cur_and_len_price;
                        o.pos_prev = cur;
                        o.back_prev = rep_index as i32;
                        o.prev1_is_char = false;
                    }
                    len_test -= 1;
                    if len_test < 2 {
                        break;
                    }
                }
                len_test = len_test_temp;

                if rep_index == 0 {
                    start_len = len_test + 1;
                }

                if len_test < num_available_full {
                    let t = core::cmp::min(num_available_full - 1 - len_test, self.num_fast_bytes);
                    let len_test2 =
                        self.mf
                            .match_len(i64::from(len_test), self.reps[rep_index], i64::from(t));
                    if len_test2 >= 2 {
                        let mut state2 = state_update_rep(state);
                        let mut pos_state_next =
                            ((position + len_test) & self.pos_state_mask) as usize;
                        let lt = i64::from(len_test);
                        let base = self.lit_base(position + len_test, self.mf.index_byte(lt - 2));
                        let cur_and_len_char_price = rep_match_price
                            + self.rep_price(rep_index, len_test, state, pos_state)
                            + self.t.price0(
                                self.is_match[(state2 << POS_STATES_BITS_MAX) + pos_state_next],
                            )
                            + self.literals.price(
                                &self.t,
                                base,
                                true,
                                self.mf
                                    .index_byte(lt - 1 - (i64::from(self.reps[rep_index]) + 1)),
                                self.mf.index_byte(lt - 1),
                            );
                        state2 = state_update_char(state2);
                        pos_state_next = ((position + len_test + 1) & self.pos_state_mask) as usize;
                        let next_match_price = cur_and_len_char_price
                            + self.t.price1(
                                self.is_match[(state2 << POS_STATES_BITS_MAX) + pos_state_next],
                            );
                        let next_rep_match_price =
                            next_match_price + self.t.price1(self.is_rep[state2]);
                        let offset = len_test + 1 + len_test2;
                        while len_end < cur + offset {
                            len_end += 1;
                            self.optimum[len_end as usize].price = INFINITY_PRICE;
                        }
                        let cur_and_len_price = next_rep_match_price
                            + self.rep_price(0, len_test2, state2, pos_state_next);
                        let o = &mut self.optimum[(cur + offset) as usize];
                        if cur_and_len_price < o.price {
                            o.price = cur_and_len_price;
                            o.pos_prev = cur + len_test + 1;
                            o.back_prev = 0;
                            o.prev1_is_char = true;
                            o.prev2 = true;
                            o.pos_prev2 = cur;
                            o.back_prev2 = rep_index as i32;
                        }
                    }
                }
            }

            if new_len > num_available {
                new_len = num_available;
                num_distance_pairs = 0;
                while new_len > self.match_distances[num_distance_pairs] {
                    num_distance_pairs += 2;
                }
                self.match_distances[num_distance_pairs] = new_len;
                num_distance_pairs += 2;
            }
            if new_len >= start_len {
                normal_match_price = match_price + self.t.price0(self.is_rep[state]);
                while len_end < cur + new_len {
                    len_end += 1;
                    self.optimum[len_end as usize].price = INFINITY_PRICE;
                }
                let mut offs = 0usize;
                while start_len > self.match_distances[offs] {
                    offs += 2;
                }
                let mut len_test = start_len;
                loop {
                    let cur_back = self.match_distances[offs + 1];
                    let mut cur_and_len_price =
                        normal_match_price + self.pos_len_price(cur_back, len_test, pos_state);
                    {
                        let o = &mut self.optimum[(cur + len_test) as usize];
                        if cur_and_len_price < o.price {
                            o.price = cur_and_len_price;
                            o.pos_prev = cur;
                            o.back_prev = (cur_back + NUM_REPS as u32) as i32;
                            o.prev1_is_char = false;
                        }
                    }
                    if len_test == self.match_distances[offs] {
                        if len_test < num_available_full {
                            let t = core::cmp::min(
                                num_available_full - 1 - len_test,
                                self.num_fast_bytes,
                            );
                            let len_test2 =
                                self.mf
                                    .match_len(i64::from(len_test), cur_back, i64::from(t));
                            if len_test2 >= 2 {
                                let mut state2 = state_update_match(state);
                                let mut pos_state_next =
                                    ((position + len_test) & self.pos_state_mask) as usize;
                                let lt = i64::from(len_test);
                                let base =
                                    self.lit_base(position + len_test, self.mf.index_byte(lt - 2));
                                let cur_and_len_char_price = cur_and_len_price
                                    + self.t.price0(
                                        self.is_match
                                            [(state2 << POS_STATES_BITS_MAX) + pos_state_next],
                                    )
                                    + self.literals.price(
                                        &self.t,
                                        base,
                                        true,
                                        self.mf.index_byte(lt - (i64::from(cur_back) + 1) - 1),
                                        self.mf.index_byte(lt - 1),
                                    );
                                state2 = state_update_char(state2);
                                pos_state_next =
                                    ((position + len_test + 1) & self.pos_state_mask) as usize;
                                let next_match_price = cur_and_len_char_price
                                    + self.t.price1(
                                        self.is_match
                                            [(state2 << POS_STATES_BITS_MAX) + pos_state_next],
                                    );
                                let next_rep_match_price =
                                    next_match_price + self.t.price1(self.is_rep[state2]);
                                let offset = len_test + 1 + len_test2;
                                while len_end < cur + offset {
                                    len_end += 1;
                                    self.optimum[len_end as usize].price = INFINITY_PRICE;
                                }
                                cur_and_len_price = next_rep_match_price
                                    + self.rep_price(0, len_test2, state2, pos_state_next);
                                let o = &mut self.optimum[(cur + offset) as usize];
                                if cur_and_len_price < o.price {
                                    o.price = cur_and_len_price;
                                    o.pos_prev = cur + len_test + 1;
                                    o.back_prev = 0;
                                    o.prev1_is_char = true;
                                    o.prev2 = true;
                                    o.pos_prev2 = cur;
                                    o.back_prev2 = (cur_back + NUM_REPS as u32) as i32;
                                }
                            }
                        }
                        offs += 2;
                        if offs == num_distance_pairs {
                            break;
                        }
                    }
                    len_test += 1;
                }
            }
        }
    }

    #[allow(clippy::needless_range_loop)]
    fn fill_distances_prices(&mut self) {
        let mut temp = [0u32; NUM_FULL_DISTANCES];
        for i in START_POS_MODEL_INDEX as usize..NUM_FULL_DISTANCES {
            let slot = self.t.pos_slot(i as u32);
            let footer = (slot >> 1) - 1;
            let base = (2 | (slot & 1)) << footer;
            temp[i] = reverse_price(
                &self.pos_encoders,
                base.wrapping_sub(slot + 1),
                footer,
                i as u32 - base,
                &self.t,
            );
        }
        for lps in 0..NUM_LEN_TO_POS_STATES {
            let st = lps << NUM_POS_SLOT_BITS;
            let enc = &self.pos_slot_encoder[lps];
            for slot in 0..self.dist_table_size {
                self.pos_slot_prices[st + slot as usize] = enc.price(&self.t, slot);
            }
            for slot in END_POS_MODEL_INDEX..self.dist_table_size {
                self.pos_slot_prices[st + slot as usize] +=
                    ((slot >> 1) - 1 - NUM_ALIGN_BITS) << NUM_BIT_PRICE_SHIFT_BITS;
            }
            let st2 = lps * NUM_FULL_DISTANCES;
            for i in 0..START_POS_MODEL_INDEX as usize {
                self.distances_prices[st2 + i] = self.pos_slot_prices[st + i];
            }
            for i in START_POS_MODEL_INDEX as usize..NUM_FULL_DISTANCES {
                self.distances_prices[st2 + i] =
                    self.pos_slot_prices[st + self.t.pos_slot(i as u32) as usize] + temp[i];
            }
        }
        self.match_price_count = 0;
    }

    fn fill_align_prices(&mut self) {
        for i in 0..ALIGN_TABLE_SIZE {
            self.align_prices[i] = self.pos_align_encoder.reverse_price(&self.t, i as u32);
        }
        self.align_price_count = 0;
    }

    fn run(&mut self) {
        if self.mf.available() == 0 {
            self.rc.flush();
            return;
        }
        // The first byte is always a literal.
        self.read_match_distances();
        let pos_state = (self.now_pos as u32 & self.pos_state_mask) as usize;
        self.rc.bit(
            &mut self.is_match,
            (self.state << POS_STATES_BITS_MAX) + pos_state,
            0,
        );
        self.state = state_update_char(self.state);
        let cur = self.mf.index_byte(-i64::from(self.additional_offset));
        let base = self.lit_base(self.now_pos as u32, self.previous_byte);
        self.literals.encode(&mut self.rc, base, cur);
        self.previous_byte = cur;
        self.additional_offset -= 1;
        self.now_pos += 1;
        if self.mf.available() == 0 {
            self.rc.flush();
            return;
        }
        loop {
            let len = self.get_optimum(self.now_pos as u32);
            let mut pos = self.back_res;
            let pos_state = (self.now_pos as u32 & self.pos_state_mask) as usize;
            let complex = (self.state << POS_STATES_BITS_MAX) + pos_state;
            let ao = i64::from(self.additional_offset);
            if len == 1 && pos == -1 {
                self.rc.bit(&mut self.is_match, complex, 0);
                let cur = self.mf.index_byte(-ao);
                let base = self.lit_base(self.now_pos as u32, self.previous_byte);
                if !state_is_char(self.state) {
                    let mb = self
                        .mf
                        .index_byte(-i64::from(self.rep_distances[0]) - 1 - ao);
                    self.literals.encode_matched(&mut self.rc, base, mb, cur);
                } else {
                    self.literals.encode(&mut self.rc, base, cur);
                }
                self.previous_byte = cur;
                self.state = state_update_char(self.state);
            } else {
                self.rc.bit(&mut self.is_match, complex, 1);
                if pos < NUM_REPS as i32 {
                    let s = self.state;
                    self.rc.bit(&mut self.is_rep, s, 1);
                    if pos == 0 {
                        self.rc.bit(&mut self.is_rep_g0, s, 0);
                        self.rc
                            .bit(&mut self.is_rep0_long, complex, u32::from(len != 1));
                    } else {
                        self.rc.bit(&mut self.is_rep_g0, s, 1);
                        if pos == 1 {
                            self.rc.bit(&mut self.is_rep_g1, s, 0);
                        } else {
                            self.rc.bit(&mut self.is_rep_g1, s, 1);
                            self.rc.bit(&mut self.is_rep_g2, s, pos as u32 - 2);
                        }
                    }
                    if len == 1 {
                        self.state = state_update_short_rep(self.state);
                    } else {
                        self.rep_match_len_encoder.encode(
                            &self.t,
                            &mut self.rc,
                            len - MATCH_MIN_LEN,
                            pos_state,
                        );
                        self.state = state_update_rep(self.state);
                    }
                    let p = pos as usize;
                    let distance = self.rep_distances[p];
                    if p != 0 {
                        for i in (1..=p).rev() {
                            self.rep_distances[i] = self.rep_distances[i - 1];
                        }
                        self.rep_distances[0] = distance;
                    }
                } else {
                    let s = self.state;
                    self.rc.bit(&mut self.is_rep, s, 0);
                    self.state = state_update_match(self.state);
                    self.len_encoder
                        .encode(&self.t, &mut self.rc, len - MATCH_MIN_LEN, pos_state);
                    pos -= NUM_REPS as i32;
                    let d = pos as u32;
                    let slot = self.t.pos_slot(d);
                    let lps = len_to_pos_state(len);
                    self.pos_slot_encoder[lps].encode(&mut self.rc, slot);
                    if slot >= START_POS_MODEL_INDEX {
                        let footer = (slot >> 1) - 1;
                        let base = (2 | (slot & 1)) << footer;
                        let reduced = d - base;
                        if slot < END_POS_MODEL_INDEX {
                            reverse_encode(
                                &mut self.pos_encoders,
                                base.wrapping_sub(slot + 1),
                                &mut self.rc,
                                footer,
                                reduced,
                            );
                        } else {
                            self.rc
                                .direct_bits(reduced >> NUM_ALIGN_BITS, footer - NUM_ALIGN_BITS);
                            self.pos_align_encoder
                                .reverse_encode(&mut self.rc, reduced & ALIGN_MASK);
                            self.align_price_count += 1;
                        }
                    }
                    for i in (1..NUM_REPS).rev() {
                        self.rep_distances[i] = self.rep_distances[i - 1];
                    }
                    self.rep_distances[0] = d;
                    self.match_price_count += 1;
                }
                self.previous_byte = self.mf.index_byte(i64::from(len) - 1 - ao);
            }
            self.additional_offset -= len;
            self.now_pos += u64::from(len);
            if self.additional_offset == 0 {
                if self.match_price_count >= 1 << 7 {
                    self.fill_distances_prices();
                }
                if self.align_price_count >= ALIGN_TABLE_SIZE as u32 {
                    self.fill_align_prices();
                }
                if self.mf.available() == 0 {
                    self.rc.flush();
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn kat_input() -> Vec<u8> {
        let mut d: Vec<u8> = (0..200u32).map(|i| ((i * i) % 251) as u8).collect();
        for _ in 0..30 {
            d.extend_from_slice(b"the quick brown fox jumps; ");
        }
        for _ in 0..2 {
            d.extend(0..=255u8);
        }
        d
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    /// Known answers from the LZMA SDK's own command-line encoder (`lzma e`, defaults,
    /// and `-mfbt2 -fb32 -lc0 -lp2 -pb0 -d16`) on a synthetic input.
    #[test]
    fn matches_the_reference_encoder() {
        let d = kat_input();
        let want = unhex(concat!(
        "00000052b80fc25b88f01c5e854223c86ef96a7e8ea73de2beae831d056901ce6505b3908b57bd5944e5330cf989665e",
        "210c6ee8f2a67d6a0430a40dba599311992d36f50c9ff56ab5770cfc0acf6003c92f22474c387bb80094b3502ac59156",
        "610c010cab2935fd59c7822663b3a3b1f778a1c17e424f38ce18ed23c35ead8f22b8b02a0b89633a46259231bd6e13b5",
        "f8275428aebf26945468bc706a55d0c271d9879586750b5ee10531b950557335caefa2bfdbd44623dbdfd476b52c72cf",
        "c9e33034eef18ea2ce3b691aa820e59598e1c8c5e7dcdd8749bbd28899f36344f6d4c731119eea7004dbe26afa3c41fe",
        "886189ac30c79bc45bc110b64392dcac1b6dc74f3ccdf50e484c6c3bfe4c395dfd2baa93ddf675807ab13db1c9fba198",
        "398dd59a009fc4ff920860c83ffcc08e14588f20c052c89ea24076bcb5ea91f43c1f892879efd29b44e1dce8756e4ba8",
        "d88adc075992df66319b21e192235b3bf8ff9ebb93d1930084a3a3353b3cb8abd8615263dbf9df3b1f759e8a1195cf9f",
        "adfa4f6a3a9a2652e7917264f1d04c653599d9b6d5e167e008daf7fb2fef1d411c96f12337962c38c97288b3c66b3a0a",
        "bf8b9e45de97d716408c14073eb63a1ba41e3c90c4c44e9046f7979305b15bc4f83304d6f1200000",
    ));
        assert_eq!(encode(&d, &Params::sdk_default()).unwrap(), want);
        let p = Params {
            lc: 0,
            lp: 2,
            pb: 0,
            dict_size: 1 << 16,
            fast_bytes: 32,
            match_finder: MatchFinder::Bt2,
        };
        let want = unhex(concat!(
        "000000428ac4b0a130ad9054768efc363d114cbbc45062fcf5696dd8a22f8a5419dc20d348e99433c4d1dd68f05e6a54",
        "7dd7abfa037b078114ed347f6eee7eb3b97869742fc0e4af5627ba3121ff38f91407ecdef0b736eb3546a6303d177566",
        "3634fb506af65cb9110d531830a7276ac77d68f71c5518242f66dc0ff9b5da66f8b00517fd28d9b5ed5168addf1e2679",
        "b7359c3ed400dc6505f2e217273865d718ca72c54e146ac09d705e23b06eae63e37dcca08e8838e047c01f20bf882bcb",
        "83841ac9e836537bea332bd26ca0a44e964d970b0e7df619a535734caa28d143609a9957f52037be476e5ad92cf9489c",
        "99cdf3517f18f23dfea184c7768481ceb99f8f506091a50e05e3c6da8acab551aed767df2c7858741a40d4c9013f6be3",
        "5670d5db1f1d0ecf871cf31d42d4d2c937eaa24052497b0a6ed954149e3d6d52052f98b32a031ba17763de4e6d1688f9",
        "0da3369a140e0971c5029d51940de74a4fd7e635bd0969811c221ab1fc4d8ab3e58c4639d7be54ebe82a23e6879567e3",
        "0121e9a8985e312b9267da75f038d1542d381fb2b412cbbfbdcadc1e23ad34e0c62e985ac53ec6007756b1bf80a4e4e7",
        "32cd0d89a77e9dddb6131876927f7b79770ffa14d133b9ae3da458c7511b8efb70df40a24a9cf3dc41b8217730e15ab8",
        "2d5c4a4cf51a9d0f8e7fbd5fa541c2438de400",
    ));
        assert_eq!(encode(&d, &p).unwrap(), want);
        let alone = encode_alone(&d, &Params::sdk_default()).unwrap();
        assert_eq!(alone[0], 0x5D);
        assert_eq!(&alone[5..13], &(d.len() as u64).to_le_bytes());
    }

    #[test]
    fn empty_and_small_inputs_encode() {
        let p = Params::sdk_default();
        assert_eq!(encode(&[], &p).unwrap().len(), 5);
        assert!(encode(b"a", &p).is_some());
        let d: Vec<u8> = (0..20000u32)
            .map(|i| ((i % 251) ^ (i / 777)) as u8)
            .collect();
        let s = encode(&d, &p).unwrap();
        assert!(s.len() < d.len());
        assert_eq!(s[0], 0);
    }

    #[test]
    fn props_round_trip() {
        let p = Params::from_props(0x5D, 1 << 23).unwrap();
        assert_eq!(p, Params::sdk_default());
        assert_eq!(p.props_byte(), 0x5D);
        assert!(Params::from_props(225, 1 << 23).is_none());
    }
}
