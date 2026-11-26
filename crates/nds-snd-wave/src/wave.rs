//! One wave: `SNDWaveParam` followed by its sample words (`SNDWaveData`).
//!
//! NitroSDK `exchannel.h` / man `SNDWaveData`:
//! `u8 format; u8 loopflag; u16 rate; u16 timer; u16 loopstart; u32 looplen;` (12 bytes),
//! then `loopstart + looplen` 32-bit words of samples. `loopstart` and `looplen` are in
//! words; without a loop `looplen` is the wave length. For IMA-ADPCM the first sample word
//! is the [`adpcm::Header`](crate::adpcm::Header).
#[allow(unused_imports)]
use crate::prelude::*;

use crate::adpcm;
use crate::{need, u16_at, u32_at, WaveError};

/// `SNDWaveFormat` (NitroSDK `channel.h`). PSG/noise (3) is a channel mode, not wave data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WaveFormat {
    Pcm8,
    Pcm16,
    Adpcm,
}

impl WaveFormat {
    pub fn from_u8(v: u8) -> Result<Self, WaveError> {
        Ok(match v {
            0 => Self::Pcm8,
            1 => Self::Pcm16,
            2 => Self::Adpcm,
            _ => {
                return Err(WaveError::InvalidField {
                    what: "wave format",
                    value: v.into(),
                })
            }
        })
    }

    pub fn to_u8(self) -> u8 {
        match self {
            Self::Pcm8 => 0,
            Self::Pcm16 => 1,
            Self::Adpcm => 2,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pcm8 => "PCM8",
            Self::Pcm16 => "PCM16",
            Self::Adpcm => "ADPCM",
        }
    }

    /// Samples held by `bytes` bytes of sample data (for ADPCM, including one header).
    pub fn samples_in(self, bytes: usize) -> usize {
        match self {
            Self::Pcm8 => bytes,
            Self::Pcm16 => bytes / 2,
            Self::Adpcm => bytes.saturating_sub(adpcm::Header::SIZE) * 2,
        }
    }

    /// Bytes needed for `samples` samples (for ADPCM, plus one header).
    pub fn bytes_for(self, samples: usize) -> usize {
        match self {
            Self::Pcm8 => samples,
            Self::Pcm16 => samples * 2,
            Self::Adpcm => adpcm::Header::SIZE + samples.div_ceil(2),
        }
    }

    /// Samples per 32-bit word of sample data.
    pub fn samples_per_word(self) -> usize {
        match self {
            Self::Pcm8 => 4,
            Self::Pcm16 => 2,
            Self::Adpcm => 8,
        }
    }
}

/// Decode `bytes` of sample data. For ADPCM `bytes` starts with the header and `count`
/// counts samples after it; for PCM, `count` samples are read from the start.
pub fn decode_samples(
    format: WaveFormat,
    bytes: &[u8],
    count: usize,
) -> Result<Vec<i16>, WaveError> {
    match format {
        WaveFormat::Pcm8 => {
            need("PCM8 samples", bytes, count)?;
            Ok(bytes[..count]
                .iter()
                .map(|&b| i16::from(b as i8) << 8)
                .collect())
        }
        WaveFormat::Pcm16 => {
            need("PCM16 samples", bytes, count * 2)?;
            Ok(bytes[..count * 2]
                .chunks_exact(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]))
                .collect())
        }
        WaveFormat::Adpcm => adpcm::decode_block(bytes, count),
    }
}

/// Encode PCM samples. PCM8 keeps the top byte of each sample (exact for decoded PCM8).
/// ADPCM continues from `header` (the header is written first); `samples` excludes it.
pub fn encode_samples(
    format: WaveFormat,
    samples: &[i16],
    header: Option<adpcm::Header>,
) -> Vec<u8> {
    match format {
        WaveFormat::Pcm8 => samples.iter().map(|&s| (s >> 8) as u8).collect(),
        WaveFormat::Pcm16 => samples.iter().flat_map(|s| s.to_le_bytes()).collect(),
        WaveFormat::Adpcm => {
            let h = header.unwrap_or(adpcm::Header {
                state: adpcm::State {
                    predictor: 0,
                    index: 0,
                },
                padding: 0,
            });
            let (codes, _) = adpcm::encode_codes(h.state, samples);
            let mut out = h.to_bytes().to_vec();
            out.extend_from_slice(&codes);
            out
        }
    }
}

/// `SNDWaveParam`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaveParam {
    pub format: WaveFormat,
    pub loop_flag: bool,
    /// Declared sampling rate in Hz.
    pub rate: u16,
    /// Channel timer: `SND_TIMER_CLOCK / rate`.
    pub timer: u16,
    /// Loop start in words.
    pub loop_start: u16,
    /// Loop length in words (the wave length after `loop_start` when not looping).
    pub loop_len: u32,
}

impl WaveParam {
    pub const SIZE: usize = 12;

    pub fn parse(b: &[u8]) -> Result<Self, WaveError> {
        need("SNDWaveParam", b, Self::SIZE)?;
        let format = WaveFormat::from_u8(b[0])?;
        let loop_flag = match b[1] {
            0 => false,
            1 => true,
            v => {
                return Err(WaveError::InvalidField {
                    what: "wave loop flag",
                    value: v.into(),
                })
            }
        };
        let timer = u16_at(b, 4);
        if timer == 0 {
            return Err(WaveError::InvalidField {
                what: "wave timer",
                value: 0,
            });
        }
        let loop_len = u32_at(b, 8);
        if loop_len > 0x003f_ffff {
            // SND_CHANNEL_LOOP_LEN_MAX
            return Err(WaveError::InvalidField {
                what: "wave loop length",
                value: loop_len.into(),
            });
        }
        Ok(Self {
            format,
            loop_flag,
            rate: u16_at(b, 2),
            timer,
            loop_start: u16_at(b, 6),
            loop_len,
        })
    }

    pub fn to_bytes(&self) -> [u8; 12] {
        let mut o = [0u8; 12];
        o[0] = self.format.to_u8();
        o[1] = self.loop_flag as u8;
        o[2..4].copy_from_slice(&self.rate.to_le_bytes());
        o[4..6].copy_from_slice(&self.timer.to_le_bytes());
        o[6..8].copy_from_slice(&self.loop_start.to_le_bytes());
        o[8..12].copy_from_slice(&self.loop_len.to_le_bytes());
        o
    }

    /// Size of the sample data in bytes: `(loopstart + looplen) * 4`.
    pub fn data_bytes(&self) -> usize {
        (usize::from(self.loop_start) + self.loop_len as usize) * 4
    }

    /// Playback rate derived from the timer (`SND_TIMER_CLOCK / timer`, rounded).
    pub fn timer_rate(&self) -> u32 {
        crate::rate_from_timer(crate::SND_TIMER_CLOCK, self.timer).unwrap_or(0)
    }

    /// Decoded sample count.
    pub fn sample_count(&self) -> usize {
        self.format.samples_in(self.data_bytes())
    }

    /// Loop start as a decoded sample index. ADPCM words count the header word, which
    /// carries no output samples.
    pub fn loop_start_sample(&self) -> usize {
        let w = usize::from(self.loop_start);
        match self.format {
            WaveFormat::Adpcm => w.saturating_sub(1) * 8,
            f => w * f.samples_per_word(),
        }
    }
}

/// `SNDWaveData`: parameters and the raw sample words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaveData {
    pub param: WaveParam,
    /// `(loopstart + looplen) * 4` bytes; ADPCM data begins with its header.
    pub samples: Vec<u8>,
}

impl WaveData {
    /// Parse a wave from the start of `b`; returns the wave and the bytes it spans.
    pub fn parse(b: &[u8]) -> Result<(Self, usize), WaveError> {
        let param = WaveParam::parse(b)?;
        let len = param.data_bytes();
        let end = WaveParam::SIZE + len;
        need("wave samples", b, end)?;
        let samples = b[WaveParam::SIZE..end].to_vec();
        if param.format == WaveFormat::Adpcm {
            if len < adpcm::Header::SIZE {
                return Err(WaveError::Inconsistent(
                    "ADPCM wave has no header word".into(),
                ));
            }
            adpcm::Header::parse(&samples)?;
        }
        Ok((Self { param, samples }, end))
    }

    pub fn byte_len(&self) -> usize {
        WaveParam::SIZE + self.samples.len()
    }

    pub fn write_to(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.param.to_bytes());
        out.extend_from_slice(&self.samples);
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(self.byte_len());
        self.write_to(&mut o);
        o
    }

    /// The ADPCM header, for ADPCM waves.
    pub fn adpcm_header(&self) -> Option<adpcm::Header> {
        (self.param.format == WaveFormat::Adpcm)
            .then(|| adpcm::Header::parse(&self.samples).ok())
            .flatten()
    }

    /// Decode to signed 16-bit PCM (PCM8 is scaled by 256).
    pub fn decode(&self) -> Result<Vec<i16>, WaveError> {
        decode_samples(self.param.format, &self.samples, self.param.sample_count())
    }

    /// Rebuild a wave from parameters and decoded PCM (ADPCM restarts from `header`).
    pub fn encode(param: WaveParam, pcm: &[i16], header: Option<adpcm::Header>) -> Self {
        Self {
            param,
            samples: encode_samples(param.format, pcm, header),
        }
    }

    /// Mono 16-bit (or 8-bit for PCM8) WAV with a `smpl` loop when the wave loops.
    pub fn to_wav(&self) -> Result<Vec<u8>, WaveError> {
        let pcm = self.decode()?;
        let lp = self.param.loop_flag.then(|| crate::wav::Loop {
            start: self.param.loop_start_sample() as u32,
            end: pcm.len() as u32,
        });
        let bits = if self.param.format == WaveFormat::Pcm8 {
            8
        } else {
            16
        };
        crate::wav::write(self.param.timer_rate(), 1, bits, &pcm, lp)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    fn param(format: WaveFormat, ls: u16, ll: u32) -> WaveParam {
        WaveParam {
            format,
            loop_flag: true,
            rate: 22050,
            timer: 759,
            loop_start: ls,
            loop_len: ll,
        }
    }

    #[test]
    fn param_roundtrip_and_units() {
        let p = param(WaveFormat::Adpcm, 3, 5);
        assert_eq!(WaveParam::parse(&p.to_bytes()).unwrap(), p);
        assert_eq!(p.data_bytes(), 32);
        assert_eq!(p.sample_count(), 56);
        assert_eq!(p.loop_start_sample(), 16);
        let p = param(WaveFormat::Pcm16, 3, 5);
        assert_eq!(p.sample_count(), 16);
        assert_eq!(p.loop_start_sample(), 6);
        assert_eq!(p.timer_rate(), 22078);
    }

    #[test]
    fn rejects_bad_fields() {
        let mut b = param(WaveFormat::Pcm8, 0, 1).to_bytes();
        b[0] = 3;
        assert!(WaveParam::parse(&b).is_err());
        let mut b = param(WaveFormat::Pcm8, 0, 1).to_bytes();
        b[1] = 2;
        assert!(WaveParam::parse(&b).is_err());
        assert!(WaveData::parse(&param(WaveFormat::Pcm8, 0, 2).to_bytes()).is_err());
    }

    #[test]
    fn pcm_reencode_exact() {
        for f in [WaveFormat::Pcm8, WaveFormat::Pcm16] {
            let p = param(f, 1, 3);
            let mut b = p.to_bytes().to_vec();
            b.extend((0..16u8).map(|i| i.wrapping_mul(29)));
            let (w, n) = WaveData::parse(&b).unwrap();
            assert_eq!(n, b.len());
            let pcm = w.decode().unwrap();
            assert_eq!(WaveData::encode(p, &pcm, None).to_bytes(), b);
        }
    }
}
