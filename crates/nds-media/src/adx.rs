//! CRI ADX and AHX streams (`.adx`, `.ahx`).
//!
//! No official document is available here, so everything is **inferred from the corpus**
//! (7,700+ distinct files from 60+ titles) and checked by internal identities on every
//! parse. All fields are big-endian.
//!
//! ```text
//! 0x00 u16 0x8000        0x02 u16 c = copyright offset; "(c)CRI" sits at c-2..c+4,
//!                                 audio data starts at c+4
//! 0x04 u8 encoding (3 = ADX blocks, 0x10/0x11 = AHX frames)
//! 0x05 u8 block bytes (18 for ADX, 0 for AHX)   0x06 u8 bits per sample (4 / 0)
//! 0x07 u8 channels       0x08 u32 sample rate   0x0C u32 samples per channel
//! 0x10 u16 high-pass cutoff (Hz; 500 in ADX, 0 in AHX)
//! 0x12 u8 version (4 ADX, 6 AHX)                0x13 u8 flags (0)
//! 0x14 .. c-2: version-4 extension (ADX):
//!   0x14 u32 (0)  0x18 4 x u16 (per-channel values, often 0x0020)
//!   when c > 0x24 (looped): 0x20 u16 (0..29)  0x22 u16 1  0x24 u32 loop enabled (1)
//!   0x28 u32 loop start sample  0x2C u32 loop start byte
//!   0x30 u32 loop end sample    0x34 u32 loop end byte    zero padding to c-2
//! ADX data: ceil(samples/32) blocks of 18 bytes per channel, channels interleaved per
//!   block, then the end block: u16 0x8001, u16 n, n bytes (zero).
//! AHX data: MPEG-audio-style frames (sync 0xFFF5E0C0), then the 16-byte end block
//!   u16 0x8001, u16 12, "AHXE(c)CRI", u16 0.
//! ```
//!
//! Loop identities (hold for every looped file): `start_byte = c + 4 + floor(start/32) *
//! 18 * channels` and `end_byte = c + 4 + ceil(end/32) * 18 * channels`. Sample rates are
//! the DS mixer's (16756991 / timer), e.g. 16364 Hz or 21819 Hz.
//!
//! Neither codec is decoded here: the ADX block coding (predictor and scale per 18-byte
//! block) and the AHX frame coding are not specified by any document we may use.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::bytes::*;
use crate::MediaError;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdxLoop {
    pub field_20: u16,
    pub field_22: u16,
    pub enabled: u32,
    pub start_sample: u32,
    pub start_byte: u32,
    pub end_sample: u32,
    pub end_byte: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adx {
    pub copyright_offset: u16,
    pub encoding: u8,
    pub block_size: u8,
    pub bits: u8,
    pub channels: u8,
    pub sample_rate: u32,
    pub samples: u32,
    pub highpass: u16,
    pub version: u8,
    pub flags: u8,
    /// Header bytes 0x14 .. copyright_offset-2 (kept whole for an exact write).
    pub extension: Vec<u8>,
    /// Coded audio: ADX blocks or AHX frames.
    pub data: Vec<u8>,
    /// The end block (`0x8001`, length, body).
    pub end_block: Vec<u8>,
    /// Bytes after the end block (ROM padding).
    pub trailing: Vec<u8>,
}

pub const AHX_END: &[u8; 16] = b"\x80\x01\x00\x0cAHXE(c)CRI\x00\x00";

impl Adx {
    pub fn probe(d: &[u8]) -> bool {
        if d.len() < 0x20 || d[0] != 0x80 || d[1] != 0 {
            return false;
        }
        let c = be16(d, 2) as usize;
        c >= 0x14 && d.len() >= c + 4 && &d[c - 2..c + 4] == b"(c)CRI"
    }

    pub fn is_ahx(&self) -> bool {
        matches!(self.encoding, 0x10 | 0x11)
    }

    pub fn parse(d: &[u8]) -> Result<Self, MediaError> {
        if !Self::probe(d) {
            return Err(MediaError::BadMagic);
        }
        let c = be16(d, 2) as usize;
        let (encoding, block_size, bits, channels) = (d[4], d[5], d[6], d[7]);
        let sample_rate = be32(d, 8);
        let samples = be32(d, 12);
        let highpass = be16(d, 16);
        let (version, flags) = (d[18], d[19]);
        if channels == 0 || channels > 2 || sample_rate == 0 {
            return Err(bad(format!("ADX: {channels} channels at {sample_rate} Hz")));
        }
        let extension = d[0x14..c - 2].to_vec();
        let data_start = c + 4;
        let (data_end, end_len) = match encoding {
            3 => {
                if block_size != 18 || bits != 4 || version != 4 {
                    return Err(bad(format!(
                        "ADX: block {block_size} bits {bits} version {version}"
                    )));
                }
                let blocks = (samples as usize).div_ceil(32) * 18 * channels as usize;
                let end = data_start + blocks;
                need(d, end, 4, "ADX end block")?;
                if be16(d, end) != 0x8001 {
                    return Err(bad("ADX: no end block after the sample blocks"));
                }
                let n = be16(d, end + 2) as usize;
                need(d, end + 4, n, "ADX end block body")?;
                if d[end + 4..end + 4 + n].iter().any(|&b| b != 0) {
                    return Err(bad("ADX: end block body is not zero"));
                }
                (end, 4 + n)
            }
            0x10 | 0x11 => {
                if block_size != 0 || bits != 0 || version != 6 || channels != 1 {
                    return Err(bad(format!(
                        "AHX: block {block_size} bits {bits} version {version}"
                    )));
                }
                // The end block is the last occurrence of the AHX end marker.
                let pos = d[data_start..]
                    .windows(16)
                    .rposition(|w| w == AHX_END)
                    .ok_or_else(|| bad("AHX: no end block"))?;
                (data_start + pos, 16)
            }
            e => return Err(bad(format!("ADX: encoding {e:#x}"))),
        };
        let a = Adx {
            copyright_offset: c as u16,
            encoding,
            block_size,
            bits,
            channels,
            sample_rate,
            samples,
            highpass,
            version,
            flags,
            extension,
            data: d[data_start..data_end].to_vec(),
            end_block: d[data_end..data_end + end_len].to_vec(),
            trailing: d[data_end + end_len..].to_vec(),
        };
        if let Some(l) = a.loop_info() {
            let bpb = 18 * channels as u32;
            let ds = data_start as u32;
            if l.start_byte != ds + l.start_sample / 32 * bpb
                || l.end_byte != ds + l.end_sample.div_ceil(32) * bpb
                || l.end_sample > samples
                || l.start_sample > l.end_sample
            {
                return Err(bad(format!(
                    "ADX: loop {l:?} disagrees with the block layout"
                )));
            }
            if a.extension[0x24..].iter().any(|&b| b != 0) {
                return Err(bad("ADX: loop header padding is not zero"));
            }
        }
        Ok(a)
    }

    /// Loop fields, present when the version-4 header extends past 0x24.
    pub fn loop_info(&self) -> Option<AdxLoop> {
        if self.is_ahx() || self.extension.len() < 0x24 {
            return None;
        }
        let e = &self.extension;
        Some(AdxLoop {
            field_20: be16(e, 0x0C),
            field_22: be16(e, 0x0E),
            enabled: be32(e, 0x10),
            start_sample: be32(e, 0x14),
            start_byte: be32(e, 0x18),
            end_sample: be32(e, 0x1C),
            end_byte: be32(e, 0x20),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(self.data.len() + 64);
        put16be(&mut v, 0x8000);
        put16be(&mut v, self.copyright_offset);
        v.extend_from_slice(&[self.encoding, self.block_size, self.bits, self.channels]);
        put32be(&mut v, self.sample_rate);
        put32be(&mut v, self.samples);
        put16be(&mut v, self.highpass);
        v.extend_from_slice(&[self.version, self.flags]);
        v.extend_from_slice(&self.extension);
        v.extend_from_slice(b"(c)CRI");
        v.extend_from_slice(&self.data);
        v.extend_from_slice(&self.end_block);
        v.extend_from_slice(&self.trailing);
        v
    }

    pub fn duration_secs(&self) -> f64 {
        self.samples as f64 / self.sample_rate as f64
    }

    pub fn info(&self) -> Value {
        let lp = self.loop_info().filter(|l| l.enabled != 0);
        json!({
            "format": if self.is_ahx() { "AHX" } else { "ADX" },
            "encoding": self.encoding,
            "channels": self.channels,
            "rate": self.sample_rate,
            "ds_timer_for_rate": (16_756_991f64 / self.sample_rate as f64).round(),
            "samples": self.samples,
            "duration_s": self.duration_secs(),
            "highpass_hz": self.highpass,
            "version": self.version,
            "header_bytes": self.copyright_offset as usize + 4,
            "loop": lp.map(|l| json!({
                "start_sample": l.start_sample, "end_sample": l.end_sample,
                "start_byte": l.start_byte, "end_byte": l.end_byte, "field_0x20": l.field_20,
            })),
            "data_bytes": self.data.len(),
            "trailing_bytes": self.trailing.len(),
        })
    }
}
