//! Stream audio with the lowercase `sadl` signature (`.sad`).
//!
//! This is engine audio, unrelated to the NITRO-Composer label files that share the
//! `.sadl` extension: a fixed header, then interleaved ADPCM (or other) sample data.
//!
//! ## Layout
//!
//! From the stream player in decompiled retail programs (a header parser that reads
//! 0x100 bytes and picks a decoder by codec byte, a chunk pump that reads from the data
//! start to the data end and stops, and two IMA-ADPCM decoders). Fields the player does
//! not read are marked *inferred* (corpus only).
//!
//! | Offset | Type | Field |
//! |---|---|---|
//! | 0x00 | `[u8; 4]` | `sadl` |
//! | 0x08 | `u32` | file size (*inferred*; 0 in a few files) |
//! | 0x0c | `u16` | tool version (*inferred*) |
//! | 0x18 | `u16` + 6 × `u8` | build time: year, month, day, hour, minute, second, extra (*inferred*) |
//! | 0x20 | `[u8; 16]` | name, NUL-padded (*inferred*) |
//! | 0x30 | `u8` | SND wave format for the raw path; its byte width enters the timer arithmetic |
//! | 0x31 | `u8` | 0/1, copied but not read (*inferred*: loop flag) |
//! | 0x32 | `u8` | channels (1 or 2) |
//! | 0x33 | `u8` | codec: `'r'` (0x72) half-rate IMA-ADPCM, `'t'` (0x74) IMA-ADPCM, others opaque |
//! | 0x34 | `[u8; 4]` | format revision; byte 0x37 is the sub-revision |
//! | 0x40 | `u32` | data end |
//! | 0x44 | `u32` | data bytes per channel (*inferred*: end − start = this × channels) |
//! | 0x48 | `u32` | data start |
//! | 0x68 | `u32` | playback low-pass cutoff in Hz, 0 = none (a playback effect) |
//! | 0x80 + 4·ch | `i16`, `u8`, `u8` | initial ADPCM predictor and step index per channel |
//!
//! After the data end the file holds nothing or 16 zero bytes (*inferred*).
//!
//! ## Codecs `'t'` and `'r'`
//!
//! IMA-ADPCM as the decompiled decoders implement it: channels alternate in 16-byte
//! blocks; a block is four little-endian `u32` words of eight 4-bit codes, low nibble
//! first. The step table is the 89-entry IMA table; the index moves by
//! `{-1,-1,-1,-1,2,4,6,8}[code & 7]`. `'t'` plays at 32728 Hz (SND timer 0x200); `'r'`
//! holds samples at half that rate and the player doubles them by interpolation. Only
//! sub-revisions 0x10 (the decompiled players) and 0x20 decode; other revisions and
//! codecs are kept opaque.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(all(test, not(feature = "std")))]
extern crate std;

/// `alloc` names the `std` prelude would otherwise provide.
#[allow(unused_imports)]
mod prelude {
    pub(crate) use alloc::borrow::ToOwned;
    pub(crate) use alloc::boxed::Box;
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
}
#[allow(unused_imports)]
use prelude::*;

pub mod catalog;

use core::fmt;

use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SadError(pub String);

impl fmt::Display for SadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::error::Error for SadError {}

pub type Result<T> = core::result::Result<T, SadError>;

fn bad(s: impl Into<String>) -> SadError {
    SadError(s.into())
}

pub const MAGIC: &[u8; 4] = b"sadl";
/// Output rate of the decompiled player (SND timer 0x200).
pub const PLAYER_RATE: u32 = 32728;
/// The smallest data start seen (codec 0 files); the decompiled player reads 0x100.
const MIN_START: usize = 0xc0;

const STEP: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

pub fn probe(d: &[u8]) -> bool {
    d.starts_with(MAGIC)
}

fn u16_at(d: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([d[o], d[o + 1]])
}

fn u32_at(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sad {
    /// Everything before the data start, verbatim (the typed fields read from it).
    pub header: Vec<u8>,
    pub data: Vec<u8>,
    /// Zero bytes after the data end (0 or 16).
    pub tail: usize,
}

impl Sad {
    pub fn parse(d: &[u8]) -> Result<Self> {
        if !probe(d) {
            return Err(bad("sadl: bad magic"));
        }
        if d.len() < MIN_START {
            return Err(bad("sadl: header truncated"));
        }
        let size = u32_at(d, 0x08) as usize;
        if size != d.len() && size != 0 {
            return Err(bad(format!("sadl: file size {size}, length {}", d.len())));
        }
        let channels = d[0x32] as usize;
        if !(1..=2).contains(&channels) {
            return Err(bad(format!("sadl: {channels} channels")));
        }
        let (end, per, start) = (
            u32_at(d, 0x40) as usize,
            u32_at(d, 0x44) as usize,
            u32_at(d, 0x48) as usize,
        );
        if !(MIN_START <= start && start <= end && end <= d.len()) {
            return Err(bad(format!(
                "sadl: data 0x{start:x}..0x{end:x} outside the file"
            )));
        }
        if start < 0x84 + 4 * channels {
            return Err(bad("sadl: data overlaps the channel states"));
        }
        if end - start != per * channels {
            return Err(bad("sadl: data size is not bytes-per-channel x channels"));
        }
        let tail = &d[end..];
        if !(tail.is_empty() || tail.len() == 16) || tail.iter().any(|&b| b != 0) {
            return Err(bad(format!(
                "sadl: {} bytes after the data end",
                tail.len()
            )));
        }
        Ok(Self {
            header: d[..start].to_vec(),
            data: d[start..end].to_vec(),
            tail: tail.len(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.header.clone();
        out.extend_from_slice(&self.data);
        out.resize(out.len() + self.tail, 0);
        out
    }

    pub fn channels(&self) -> usize {
        self.header[0x32] as usize
    }

    pub fn codec(&self) -> u8 {
        self.header[0x33]
    }

    pub fn revision(&self) -> u8 {
        self.header[0x37]
    }

    pub fn wave_format(&self) -> u8 {
        self.header[0x30]
    }

    pub fn name(&self) -> String {
        let n = &self.header[0x20..0x30];
        let n = &n[..n.iter().position(|&b| b == 0).unwrap_or(16)];
        n.iter().map(|&b| b as char).collect()
    }

    pub fn lowpass_hz(&self) -> u32 {
        u32_at(&self.header, 0x68)
    }

    /// Initial (predictor, step index) per channel.
    pub fn initial_states(&self) -> Vec<(i16, u8)> {
        (0..self.channels())
            .map(|c| {
                let o = 0x80 + 4 * c;
                (u16_at(&self.header, o) as i16, self.header[o + 2])
            })
            .collect()
    }

    /// Codec name, and whether this crate decodes it (`'r'`/`'t'` at sub-revision 0x10/0x20).
    pub fn codec_name(&self) -> String {
        match self.codec() {
            0x72 => "ima-adpcm-half-rate".into(),
            0x74 => "ima-adpcm".into(),
            c => format!("0x{c:02x}"),
        }
    }

    pub fn decodable(&self) -> bool {
        matches!(self.codec(), 0x72 | 0x74) && matches!(self.revision(), 0x10 | 0x20)
    }

    /// Sample rate of the decoded stream.
    pub fn sample_rate(&self) -> Option<u32> {
        match self.codec() {
            0x72 => Some(PLAYER_RATE / 2),
            0x74 => Some(PLAYER_RATE),
            _ => None,
        }
    }

    /// Decoded samples per channel; `None` for a codec this crate keeps opaque.
    pub fn decode(&self) -> Option<Result<Vec<Vec<i16>>>> {
        if !self.decodable() {
            return None;
        }
        let ch = self.channels();
        if !self.data.len().is_multiple_of(16 * ch) {
            return Some(Err(bad("sadl: data is not whole 16-byte channel blocks")));
        }
        let mut out = Vec::with_capacity(ch);
        for (c, (pred0, idx0)) in self.initial_states().into_iter().enumerate() {
            if idx0 > 88 {
                return Some(Err(bad(format!("sadl: initial step index {idx0}"))));
            }
            let (mut pred, mut idx) = (i32::from(pred0), i32::from(idx0));
            let mut o = Vec::with_capacity(self.data.len() * 2 / ch);
            for blk in self.data.chunks_exact(16).skip(c).step_by(ch) {
                for w in blk.chunks_exact(4) {
                    let mut w = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
                    for _ in 0..8 {
                        let n = (w & 15) as i32;
                        w >>= 4;
                        let s = STEP[idx as usize];
                        let mut diff = s >> 3;
                        if n & 1 != 0 {
                            diff += s >> 2;
                        }
                        if n & 2 != 0 {
                            diff += s >> 1;
                        }
                        if n & 4 != 0 {
                            diff += s;
                        }
                        pred = if n & 8 != 0 {
                            (pred - diff).max(-0x8000)
                        } else {
                            (pred + diff).min(0x7fff)
                        };
                        idx = (idx + INDEX[(n & 7) as usize]).clamp(0, 88);
                        o.push(pred as i16);
                    }
                }
            }
            out.push(o);
        }
        Some(Ok(out))
    }

    /// The decoded stream as a 16-bit PCM WAVE file.
    pub fn to_wav(&self) -> Option<Result<Vec<u8>>> {
        let rate = self.sample_rate()?;
        let pcm = match self.decode()? {
            Ok(p) => p,
            Err(e) => return Some(Err(e)),
        };
        let ch = pcm.len() as u16;
        let n = pcm.first().map_or(0, Vec::len);
        let bytes = n * ch as usize * 2;
        let mut w = Vec::with_capacity(44 + bytes);
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&((36 + bytes) as u32).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&ch.to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&(rate * u32::from(ch) * 2).to_le_bytes());
        w.extend_from_slice(&(ch * 2).to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&(bytes as u32).to_le_bytes());
        for i in 0..n {
            for c in &pcm {
                w.extend_from_slice(&c[i].to_le_bytes());
            }
        }
        Some(Ok(w))
    }

    pub fn to_json(&self) -> Value {
        let h = &self.header;
        json!({
            "name": self.name(),
            "file_size_field": u32_at(h, 0x08),
            "tool_version": u16_at(h, 0x0c),
            "built": format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                u16_at(h, 0x18), h[0x1a], h[0x1b], h[0x1c], h[0x1d], h[0x1e]),
            "wave_format": self.wave_format(),
            "flag_31": h[0x31],
            "channels": self.channels(),
            "codec": self.codec_name(),
            "format_revision": format!("{:02x}{:02x}{:02x}{:02x}", h[0x34], h[0x35], h[0x36], h[0x37]),
            "data_start": h.len(),
            "data_bytes": self.data.len(),
            "tail": self.tail,
            "lowpass_hz": self.lowpass_hz(),
            "initial_states": self.initial_states(),
            "decoded": self.decodable(),
            "sample_rate": self.sample_rate().filter(|_| self.decodable()),
        })
    }
}
