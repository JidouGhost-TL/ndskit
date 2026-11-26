//! IMA-ADPCM as the DS sound hardware plays it.
//!
//! Layout (NITRO Programming Manual 1.44 §13.1.1.3; NitroSDK man `SNDWaveData`): the first
//! 32-bit word is a header holding the initial sample (`s16 prevsample`, bits 0–15) and the
//! initial step-table index (`u8 previndex`, bits 16–22), with the top byte zero. Every
//! following byte holds two 4-bit codes, the low nibble first ("Data 0" at bits 0–3).
//!
//! The codes, step table and index table are those of the IMA ADPCM recommendation that
//! the documents name ("IMA-ADPCM"): 89 step sizes and a ±index adjustment per code
//! magnitude, with the predictor clamped to the signed 16-bit range and the index to
//! `0..=88`. The arithmetic is `formatkit_codec::ima_adpcm` (low nibble first, header
//! predictor as state only); this module keeps the DS framing and its error types.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::WaveError;
use formatkit_codec::ima_adpcm::{
    decode_ima_adpcm_block, decode_ima_adpcm_codes, encode_ima_adpcm_codes_nearest, ImaAdpcmState,
    ImaHeaderSample, ImaNibbleOrder, IMA_INDEX_TABLE, IMA_MAX_STEP_INDEX, IMA_STEP_TABLE,
};

/// DS codes: the low nibble of each byte comes first.
const ORDER: ImaNibbleOrder = ImaNibbleOrder::LowFirst;

/// IMA ADPCM step sizes (`formatkit_codec::ima_adpcm::IMA_STEP_TABLE`, widened).
pub const STEP_TABLE: [i32; 89] = {
    let mut t = [0i32; 89];
    let mut i = 0;
    while i < 89 {
        t[i] = IMA_STEP_TABLE[i] as i32;
        i += 1;
    }
    t
};

/// IMA ADPCM index adjustment per code magnitude (`code & 7`).
pub const INDEX_TABLE: [i32; 8] = {
    let mut t = [0i32; 8];
    let mut i = 0;
    while i < 8 {
        t[i] = IMA_INDEX_TABLE[i] as i32;
        i += 1;
    }
    t
};

/// Largest step-table index.
pub const MAX_INDEX: u8 = IMA_MAX_STEP_INDEX;

/// Decoder state: the last sample and the step-table index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct State {
    pub predictor: i16,
    pub index: u8,
}

impl From<State> for ImaAdpcmState {
    fn from(s: State) -> Self {
        Self {
            predictor: s.predictor,
            step_index: s.index,
        }
    }
}

impl From<ImaAdpcmState> for State {
    fn from(s: ImaAdpcmState) -> Self {
        Self {
            predictor: s.predictor,
            index: s.step_index,
        }
    }
}

/// The 4-byte header that starts every ADPCM wave and stream block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub state: State,
    /// The top header byte (zero in conforming data), kept for exact writes.
    pub padding: u8,
}

impl Header {
    pub const SIZE: usize = 4;

    pub fn parse(b: &[u8]) -> Result<Self, WaveError> {
        crate::need("ADPCM header", b, Self::SIZE)?;
        let index = b[2];
        if index > MAX_INDEX {
            return Err(WaveError::InvalidField {
                what: "ADPCM initial step index",
                value: index.into(),
            });
        }
        Ok(Self {
            state: State {
                predictor: i16::from_le_bytes([b[0], b[1]]),
                index,
            },
            padding: b[3],
        })
    }

    pub fn to_bytes(&self) -> [u8; 4] {
        let p = self.state.predictor.to_le_bytes();
        [p[0], p[1], self.state.index, self.padding]
    }
}

impl State {
    /// Apply one 4-bit code and return the new sample.
    pub fn step(&mut self, code: u8) -> i16 {
        let mut s = ImaAdpcmState::from(*self);
        let out = s.decode_code(code);
        *self = s.into();
        out
    }
}

/// Decode `count` samples from `codes` (the bytes after the header), starting at `state`.
pub fn decode_codes(state: State, codes: &[u8], count: usize) -> Result<Vec<i16>, WaveError> {
    if count.div_ceil(2) > codes.len() {
        return Err(WaveError::Truncated {
            what: "ADPCM codes",
            need: count.div_ceil(2),
            have: codes.len(),
        });
    }
    decode_ima_adpcm_codes(state.into(), codes, count, ORDER)
        .map(|(pcm, _)| pcm)
        .map_err(|e| WaveError::Inconsistent(format!("ADPCM codes: {e}")))
}

/// Decode a block that starts with its header. `count` is the number of samples after the
/// header (the header's own sample is the state, not an output sample:
/// `ImaHeaderSample::StateOnly`).
pub fn decode_block(block: &[u8], count: usize) -> Result<Vec<i16>, WaveError> {
    Header::parse(block)?;
    if count.div_ceil(2) > block.len() - Header::SIZE {
        return Err(WaveError::Truncated {
            what: "ADPCM codes",
            need: count.div_ceil(2),
            have: block.len() - Header::SIZE,
        });
    }
    decode_ima_adpcm_block(block, count, ORDER, ImaHeaderSample::StateOnly)
        .map_err(|e| WaveError::Inconsistent(format!("ADPCM block: {e}")))
}

/// Encode samples into codes (no header), starting from `state`. Returns the codes and
/// the state after the last sample. An odd final sample leaves the high nibble zero.
///
/// When the samples are exactly reachable from `state` (decoded ADPCM), the codes
/// reproduce them exactly: codes that yield the same sample but a different step index
/// (clamped steps) are resolved by searching the index paths. Otherwise each sample takes
/// the nearest code (`encode_ima_adpcm_codes_nearest`).
///
/// The exact search stays here rather than using `encode_ima_adpcm_codes_exact`: that
/// one prefers the lowest step index where this takes the first surviving path, which
/// reproduces the original codes more often on the corpus (38,886 vs 38,881 of 38,951
/// SDAT waves), and it is about six times slower on long streams.
pub fn encode_codes(state: State, samples: &[i16]) -> (Vec<u8>, State) {
    if let Some(r) = encode_codes_exact(state, samples) {
        return r;
    }
    let (codes, end) = encode_ima_adpcm_codes_nearest(state.into(), samples, ORDER);
    (codes, end.into())
}

/// `ImaAdpcmState::decode_code` over the same tables, inlined for the exact search's
/// inner loop (a cross-crate call there doubles the corpus sweep time). Unit-tested
/// against `decode_code` for every state and code.
#[inline(always)]
fn step_inline(predictor: i16, index: u8, code: u8) -> (i16, u8) {
    let step = STEP_TABLE[usize::from(index.min(MAX_INDEX))];
    let mut diff = step >> 3;
    if code & 1 != 0 {
        diff += step >> 2;
    }
    if code & 2 != 0 {
        diff += step >> 1;
    }
    if code & 4 != 0 {
        diff += step;
    }
    let p = i32::from(predictor);
    let p = if code & 8 != 0 { p - diff } else { p + diff };
    let index = (i32::from(index.min(MAX_INDEX)) + INDEX_TABLE[usize::from(code & 7)])
        .clamp(0, i32::from(MAX_INDEX)) as u8;
    (p.clamp(i16::MIN.into(), i16::MAX.into()) as i16, index)
}

/// Exact encoding: a forward pass over the step indices that can reproduce each sample
/// (the predictor is fixed by the sample, so the index is the only free state), then a
/// backward pass along the first surviving path. Linear in the sample count.
fn encode_codes_exact(state: State, samples: &[i16]) -> Option<(Vec<u8>, State)> {
    #[derive(Clone, Copy)]
    struct Node {
        index: u8,
        code: u8,
        prev: u32,
    }
    let mut nodes: Vec<Node> = Vec::with_capacity(samples.len() + 1);
    let mut layer_start: Vec<u32> = Vec::with_capacity(samples.len() + 2);
    layer_start.push(0);
    nodes.push(Node {
        index: state.index,
        code: 0,
        prev: u32::MAX,
    });
    let mut predictor = state.predictor;
    for &target in samples {
        let lo = *layer_start.last().unwrap() as usize;
        let hi = nodes.len();
        layer_start.push(hi as u32);
        let mut seen = [false; 89];
        for at in lo..hi {
            let from = nodes[at].index;
            for code in 0..16u8 {
                let (sample, index) = step_inline(predictor, from, code);
                if sample == target && !seen[usize::from(index)] {
                    seen[usize::from(index)] = true;
                    nodes.push(Node {
                        index,
                        code,
                        prev: at as u32,
                    });
                }
            }
        }
        if nodes.len() == hi {
            return None;
        }
        predictor = target;
    }
    let last = *layer_start.last().unwrap() as usize;
    let end = State {
        predictor,
        index: nodes[last].index,
    };
    let mut codes = vec![0u8; samples.len()];
    let mut at = last;
    for i in (0..samples.len()).rev() {
        codes[i] = nodes[at].code;
        at = nodes[at].prev as usize;
    }
    let mut out = vec![0u8; samples.len().div_ceil(2)];
    for (i, &code) in codes.iter().enumerate() {
        out[i / 2] |= if i % 2 == 0 { code } else { code << 4 };
    }
    Some((out, end))
}

/// Encode a PCM16 block with a header. The header takes the first sample as the
/// predictor and `index` as the initial step index; the remaining samples become codes.
pub fn encode_block(samples: &[i16], index: u8) -> Vec<u8> {
    let first = samples.first().copied().unwrap_or(0);
    let state = State {
        predictor: first,
        index: index.min(MAX_INDEX),
    };
    let header = Header { state, padding: 0 };
    let rest = samples.get(1..).unwrap_or(&[]);
    let (codes, _) = encode_codes(state, rest);
    let mut out = header.to_bytes().to_vec();
    out.extend_from_slice(&codes);
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn step_matches_reference_arithmetic() {
        let mut s = State {
            predictor: 0,
            index: 0,
        };
        // step 7: code 7 → 7>>3 + 7>>2 + 7>>1 + 7 = 0+1+3+7 = 11.
        assert_eq!(s.step(7), 11);
        assert_eq!(s.index, 8);
        // step 16 (index 8): code 0x8 → -(16>>3) = -2.
        assert_eq!(s.step(8), 9);
        assert_eq!(s.index, 7);
    }

    #[test]
    fn clamps() {
        let mut s = State {
            predictor: 32000,
            index: 88,
        };
        assert_eq!(s.step(7), i16::MAX);
        assert_eq!(s.index, 88);
        let mut s = State {
            predictor: -32000,
            index: 1,
        };
        s.index = 88;
        assert_eq!(s.step(15), i16::MIN);
        let mut s = State {
            predictor: 0,
            index: 0,
        };
        s.step(0);
        assert_eq!(s.index, 0);
    }

    #[test]
    fn inline_step_matches_formatkit() {
        for index in 0..=MAX_INDEX {
            for predictor in [i16::MIN, -20000, -1, 0, 1, 12345, i16::MAX] {
                for code in 0..16u8 {
                    let mut s = ImaAdpcmState::new(predictor, index).unwrap();
                    let sample = s.decode_code(code);
                    assert_eq!(step_inline(predictor, index, code), (sample, s.step_index));
                }
            }
        }
    }

    #[test]
    fn header_rejects_bad_index() {
        assert!(Header::parse(&[0, 0, 89, 0]).is_err());
        let h = Header::parse(&[0x34, 0x12, 88, 0]).unwrap();
        assert_eq!(h.state.predictor, 0x1234);
        assert_eq!(h.to_bytes(), [0x34, 0x12, 88, 0]);
    }

    #[test]
    fn decode_reencode_is_identical() {
        let codes: Vec<u8> = (0..200u32).map(|i| (i * 37 + 11) as u8).collect();
        let state = State {
            predictor: -1234,
            index: 20,
        };
        let pcm = decode_codes(state, &codes, 400).unwrap();
        let (again, _) = encode_codes(state, &pcm);
        assert_eq!(decode_codes(state, &again, 400).unwrap(), pcm);
    }

    #[test]
    fn encoder_tracks_a_sine() {
        let pcm: Vec<i16> = (0..1000)
            .map(|i| ((i as f64 * 0.05).sin() * 12000.0) as i16)
            .collect();
        let block = encode_block(&pcm, 0);
        let dec = decode_block(&block, pcm.len() - 1).unwrap();
        let err: i64 = dec
            .iter()
            .zip(&pcm[1..])
            .skip(100)
            .map(|(a, b)| (i64::from(*a) - i64::from(*b)).abs())
            .max()
            .unwrap();
        assert!(err < 2000, "max error {err}");
    }
}
