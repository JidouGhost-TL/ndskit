//! STRM: stream data as `strmconv` writes it (SoundToolManual §9, SoundArchiveManual §7).
//!
//! A NITRO-System file (`STRM`) with a `HEAD` block and a `DATA` block. The official
//! documents give the framing, the formats (PCM8, PCM16, ADPCM), any channel count, one
//! loop, and the stream timer clock (`NNS_SND_STRM_TIMER_CLOCK = SND_TIMER_CLOCK / 32`,
//! `nnsys/snd/stream.h`). They do not give the `HEAD` layout; the fields of [`StrmHead`]
//! were established from the corpus, and every parse cross-checks them:
//!
//! - `sample_count == (block_count - 1) * block_samples + last_block_samples`;
//! - for multi-block streams, `block_samples` is what `block_len` bytes hold;
//! - `data_offset` is the offset of the `DATA` payload.
//!
//! `rate == NNS_SND_STRM_TIMER_CLOCK / timer` holds for every stream inside a sound
//! archive but not for every loose one, so it is reported
//! ([`StrmHead::rate_matches_timer`]) rather than enforced.
//!
//! `DATA` interleaves the channels block by block: block 0 of channel 0, block 0 of
//! channel 1, …, then block 1, and so on. Every block is `block_len` bytes except the last,
//! which is `last_block_len` bytes per channel, packed back to back; the block then pads to
//! a 4-byte boundary. Each ADPCM block starts with its own 4-byte
//! [`adpcm::Header`](crate::adpcm::Header).
//!
//! An empty stream has `block_count == 0`, `sample_count == 0` and an empty `DATA`.
//!
//! A few single-block ADPCM streams count the last block without its header (their last
//! block is `last_block_len + 4` bytes per channel); [`Strm::last_stride`] records the
//! actual size so the write stays exact.
#[allow(unused_imports)]
use crate::prelude::*;

use nds_nitro::{NitroFile, Signature};

use crate::wave::{decode_samples, encode_samples, WaveFormat};
use crate::{adpcm, u16_at, u32_at, WaveError};

pub const SIGNATURE: [u8; 4] = *b"STRM";
pub const HEAD: [u8; 4] = *b"HEAD";
pub const DATA: [u8; 4] = *b"DATA";
/// `HEAD` payload size.
pub const HEAD_SIZE: usize = 72;
/// Ceiling on channels × blocks before allocating per-block tables.
pub const MAX_BLOCKS: u64 = 1 << 24;

/// The `HEAD` block payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrmHead {
    pub format: WaveFormat,
    pub loop_flag: bool,
    pub channels: u8,
    /// Byte after the channel count (zero in the corpus), kept for exact writes.
    pub padding: u8,
    /// Sampling rate in Hz.
    pub rate: u16,
    /// Stream timer in `NNS_SND_STRM_TIMER_CLOCK` ticks per sample.
    pub timer: u16,
    /// Loop start, in samples.
    pub loop_start: u32,
    /// Samples per channel.
    pub sample_count: u32,
    /// File offset of the `DATA` payload.
    pub data_offset: u32,
    pub block_count: u32,
    /// Bytes per channel in every block but the last.
    pub block_len: u32,
    pub block_samples: u32,
    pub last_block_len: u32,
    pub last_block_samples: u32,
    /// Trailing reserved bytes (zero in the corpus), kept for exact writes.
    pub reserved: [u8; 32],
}

impl StrmHead {
    pub fn parse(b: &[u8]) -> Result<Self, WaveError> {
        if b.len() != HEAD_SIZE {
            return Err(WaveError::Inconsistent(format!(
                "HEAD payload is {} bytes, expected {HEAD_SIZE}",
                b.len()
            )));
        }
        let format = WaveFormat::from_u8(b[0])?;
        let loop_flag = match b[1] {
            0 => false,
            1 => true,
            v => {
                return Err(WaveError::InvalidField {
                    what: "STRM loop flag",
                    value: v.into(),
                })
            }
        };
        let mut reserved = [0u8; 32];
        reserved.copy_from_slice(&b[40..72]);
        Ok(Self {
            format,
            loop_flag,
            channels: b[2],
            padding: b[3],
            rate: u16_at(b, 4),
            timer: u16_at(b, 6),
            loop_start: u32_at(b, 8),
            sample_count: u32_at(b, 12),
            data_offset: u32_at(b, 16),
            block_count: u32_at(b, 20),
            block_len: u32_at(b, 24),
            block_samples: u32_at(b, 28),
            last_block_len: u32_at(b, 32),
            last_block_samples: u32_at(b, 36),
            reserved,
        })
    }

    pub fn to_bytes(&self) -> [u8; HEAD_SIZE] {
        let mut o = [0u8; HEAD_SIZE];
        o[0] = self.format.to_u8();
        o[1] = self.loop_flag as u8;
        o[2] = self.channels;
        o[3] = self.padding;
        o[4..6].copy_from_slice(&self.rate.to_le_bytes());
        o[6..8].copy_from_slice(&self.timer.to_le_bytes());
        for (i, v) in [
            self.loop_start,
            self.sample_count,
            self.data_offset,
            self.block_count,
            self.block_len,
            self.block_samples,
            self.last_block_len,
            self.last_block_samples,
        ]
        .into_iter()
        .enumerate()
        {
            o[8 + 4 * i..12 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        o[40..].copy_from_slice(&self.reserved);
        o
    }

    /// Playback rate derived from the timer (`NNS_SND_STRM_TIMER_CLOCK / timer`, rounded).
    pub fn timer_rate(&self) -> u32 {
        crate::rate_from_timer(crate::NNS_SND_STRM_TIMER_CLOCK, self.timer).unwrap_or(0)
    }

    /// True when `rate == NNS_SND_STRM_TIMER_CLOCK / timer` (integer division), as in
    /// every `strmconv` stream of the corpus; a few loose streams from other tools differ.
    pub fn rate_matches_timer(&self) -> bool {
        self.timer != 0
            && u32::from(self.rate) == crate::NNS_SND_STRM_TIMER_CLOCK / u32::from(self.timer)
    }

    fn validate(&self) -> Result<(), WaveError> {
        let bad = |what, value: u64| Err(WaveError::InvalidField { what, value });
        if self.channels == 0 || self.channels > crate::NNS_SND_STRM_CHANNEL_MAX {
            return bad("STRM channel count", self.channels.into());
        }
        if self.timer == 0 {
            return bad("STRM timer", 0);
        }
        if self.block_count == 0 {
            // An empty stream: no samples and no blocks (the block fields keep the
            // converter's nominal values and are not cross-checked).
            if self.sample_count != 0 {
                return bad("STRM block count", 0);
            }
            return Ok(());
        }
        if u64::from(self.block_count) * u64::from(self.channels) > MAX_BLOCKS {
            return bad("STRM block count", self.block_count.into());
        }
        if self.block_len == 0 || self.last_block_len == 0 || self.last_block_len > self.block_len {
            return Err(WaveError::Inconsistent(format!(
                "block length {} / last block length {}",
                self.block_len, self.last_block_len
            )));
        }
        if self.block_count > 1
            && self.format.samples_in(self.block_len as usize) != self.block_samples as usize
        {
            return Err(WaveError::Inconsistent(format!(
                "{} bytes of {} hold {} samples, header says {}",
                self.block_len,
                self.format.label(),
                self.format.samples_in(self.block_len as usize),
                self.block_samples
            )));
        }
        let total = u64::from(self.block_count - 1) * u64::from(self.block_samples)
            + u64::from(self.last_block_samples);
        if total != u64::from(self.sample_count) {
            return Err(WaveError::Inconsistent(format!(
                "sample count {} != blocks {}",
                self.sample_count, total
            )));
        }
        if self.loop_flag && self.loop_start >= self.sample_count {
            return Err(WaveError::Inconsistent(format!(
                "loop start {} past {} samples",
                self.loop_start, self.sample_count
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Strm {
    pub version: u16,
    pub head: StrmHead,
    /// Per channel: its blocks concatenated (`block_len` bytes each, then `last_stride`).
    pub channels: Vec<Vec<u8>>,
    /// Bytes per channel in the last block as stored (`last_block_len`, or
    /// `last_block_len + 4` for the header-less count).
    pub last_stride: u32,
    /// Alignment bytes at the end of `DATA`.
    pub data_padding: Vec<u8>,
    /// Bytes after `fileSize` in the buffer (container alignment).
    pub trailing: Vec<u8>,
}

impl Strm {
    pub fn parse(data: &[u8]) -> Result<Self, WaveError> {
        let file = NitroFile::parse(data)?;
        if file.header.signature.as_stored() != SIGNATURE {
            return Err(WaveError::Blocks(format!(
                "signature {:?} is not STRM",
                file.header.signature
            )));
        }
        crate::swav::expect_blocks(&file, &[HEAD, DATA])?;
        let head = StrmHead::parse(file.blocks[0].payload)?;
        head.validate()?;
        let data_block = &file.blocks[1];
        if head.data_offset as usize != data_block.offset + 8 {
            return Err(WaveError::Inconsistent(format!(
                "data offset {:#x}, DATA payload at {:#x}",
                head.data_offset,
                data_block.offset + 8
            )));
        }
        let payload = data_block.payload;
        let ch = head.channels as usize;
        if head.block_count == 0 {
            if payload.len() >= 4 {
                return Err(WaveError::Inconsistent(format!(
                    "empty stream has {} bytes of DATA",
                    payload.len()
                )));
            }
            return Ok(Self {
                version: file.header.version,
                head,
                channels: vec![Vec::new(); ch],
                last_stride: 0,
                data_padding: payload.to_vec(),
                trailing: file.trailing.to_vec(),
            });
        }
        let full = (head.block_count as usize - 1)
            .checked_mul(head.block_len as usize)
            .and_then(|v| v.checked_mul(ch))
            .ok_or_else(|| WaveError::Inconsistent("block sizes overflow".into()))?;
        let rem = payload
            .len()
            .checked_sub(full)
            .ok_or(WaveError::Truncated {
                what: "STRM DATA blocks",
                need: full,
                have: payload.len(),
            })?;
        let lbl = head.last_block_len as usize;
        let mut candidates = vec![lbl];
        if head.format == WaveFormat::Adpcm {
            candidates.push(lbl + adpcm::Header::SIZE);
        }
        let stride = candidates
            .into_iter()
            .find(|&s| ch * s <= rem && rem < ch * s + 4)
            .ok_or_else(|| {
                WaveError::Inconsistent(format!("last block area is {rem} bytes for {ch} x {lbl}"))
            })?;
        let mut channels = vec![Vec::with_capacity(full / ch + stride); ch];
        let bl = head.block_len as usize;
        for b in 0..head.block_count as usize - 1 {
            for (c, out) in channels.iter_mut().enumerate() {
                let o = (b * ch + c) * bl;
                out.extend_from_slice(&payload[o..o + bl]);
            }
        }
        for (c, out) in channels.iter_mut().enumerate() {
            let o = full + c * stride;
            out.extend_from_slice(&payload[o..o + stride]);
        }
        let strm = Self {
            version: file.header.version,
            head,
            channels,
            last_stride: stride as u32,
            data_padding: payload[full + ch * stride..].to_vec(),
            trailing: file.trailing.to_vec(),
        };
        // ADPCM headers must be valid in every block.
        if strm.head.format == WaveFormat::Adpcm {
            for c in 0..ch {
                for b in 0..strm.head.block_count as usize {
                    adpcm::Header::parse(strm.block(c, b)).map_err(|e| {
                        WaveError::Inconsistent(format!("channel {c} block {b}: {e}"))
                    })?;
                }
            }
        }
        if strm.head.last_block_samples as usize
            > strm.block_capacity(strm.head.block_count as usize - 1)
        {
            return Err(WaveError::Inconsistent(format!(
                "last block holds {} samples, header says {}",
                strm.block_capacity(strm.head.block_count as usize - 1),
                strm.head.last_block_samples
            )));
        }
        Ok(strm)
    }

    /// The bytes of block `b` of channel `c`.
    pub fn block(&self, c: usize, b: usize) -> &[u8] {
        let bl = self.head.block_len as usize;
        let o = b * bl;
        let len = if b + 1 == self.head.block_count as usize {
            self.last_stride as usize
        } else {
            bl
        };
        &self.channels[c][o..o + len]
    }

    fn block_capacity(&self, b: usize) -> usize {
        self.head.format.samples_in(self.block(0, b).len())
    }

    fn block_sample_count(&self, b: usize) -> usize {
        if b + 1 == self.head.block_count as usize {
            self.head.last_block_samples as usize
        } else {
            self.head.block_samples as usize
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let bl = self.head.block_len as usize;
        let nb = self.head.block_count as usize;
        let mut data = Vec::with_capacity(self.channels.iter().map(Vec::len).sum::<usize>() + 4);
        for b in 0..nb.saturating_sub(1) {
            for c in &self.channels {
                data.extend_from_slice(&c[b * bl..(b + 1) * bl]);
            }
        }
        if nb > 0 {
            for c in &self.channels {
                data.extend_from_slice(&c[(nb - 1) * bl..]);
            }
        }
        data.extend_from_slice(&self.data_padding);
        crate::write_framed(
            Signature(SIGNATURE),
            self.version,
            &[
                (Signature(HEAD), &self.head.to_bytes()),
                (Signature(DATA), &data),
            ],
            &self.trailing,
        )
    }

    /// Decode every channel to signed 16-bit PCM (PCM8 scaled by 256).
    pub fn decode(&self) -> Result<Vec<Vec<i16>>, WaveError> {
        let mut out = Vec::with_capacity(self.channels.len());
        for c in 0..self.channels.len() {
            let mut pcm = Vec::with_capacity(self.head.sample_count as usize);
            for b in 0..self.head.block_count as usize {
                pcm.extend(decode_samples(
                    self.head.format,
                    self.block(c, b),
                    self.block_sample_count(b),
                )?);
            }
            out.push(pcm);
        }
        Ok(out)
    }

    /// Re-encode from decoded PCM into the same layout. ADPCM blocks restart from their
    /// stored headers; bytes no sample covers (padding nibbles) are kept.
    pub fn with_pcm(&self, pcm: &[Vec<i16>]) -> Result<Self, WaveError> {
        if pcm.len() != self.channels.len()
            || pcm
                .iter()
                .any(|p| p.len() != self.head.sample_count as usize)
        {
            return Err(WaveError::Inconsistent(
                "PCM shape does not match the stream".into(),
            ));
        }
        let mut out = self.clone();
        let bl = self.head.block_len as usize;
        let spb = self.head.block_samples as usize;
        for (c, chan) in out.channels.iter_mut().enumerate() {
            for b in 0..self.head.block_count as usize {
                let orig = self.block(c, b);
                let n = self.block_sample_count(b);
                let samples = &pcm[c][b * spb..b * spb + n];
                let header = (self.head.format == WaveFormat::Adpcm)
                    .then(|| adpcm::Header::parse(orig))
                    .transpose()?;
                let mut enc = encode_samples(self.head.format, samples, header);
                if self.head.format == WaveFormat::Adpcm && n % 2 == 1 {
                    // keep the unused high nibble of the last code byte
                    let last = enc.len() - 1;
                    enc[last] |= orig[last] & 0xf0;
                }
                let dst = &mut chan[b * bl..b * bl + orig.len()];
                dst[..enc.len()].copy_from_slice(&enc);
            }
        }
        Ok(out)
    }

    /// Interleaved WAV (8-bit for PCM8, else 16-bit) with a `smpl` loop when the stream
    /// loops; the rate comes from the stream timer.
    pub fn to_wav(&self) -> Result<Vec<u8>, WaveError> {
        let chans = self.decode()?;
        let n = self.head.sample_count as usize;
        let mut inter = Vec::with_capacity(n * chans.len());
        for i in 0..n {
            for c in &chans {
                inter.push(c[i]);
            }
        }
        let lp = self.head.loop_flag.then_some(crate::wav::Loop {
            start: self.head.loop_start,
            end: self.head.sample_count,
        });
        let bits = if self.head.format == WaveFormat::Pcm8 {
            8
        } else {
            16
        };
        crate::wav::write(self.head.timer_rate(), chans.len() as u16, bits, &inter, lp)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    fn head(format: WaveFormat, channels: u8, nb: u32, bl: u32, lbl: u32) -> StrmHead {
        let spb = format.samples_in(bl as usize) as u32;
        let lbs = format.samples_in(lbl as usize) as u32;
        StrmHead {
            format,
            loop_flag: true,
            channels,
            padding: 0,
            rate: (crate::NNS_SND_STRM_TIMER_CLOCK / 32) as u16,
            timer: 32,
            loop_start: 3,
            sample_count: (nb - 1) * spb + lbs,
            data_offset: 0x68,
            block_count: nb,
            block_len: bl,
            block_samples: spb,
            last_block_len: lbl,
            last_block_samples: lbs,
            reserved: [0; 32],
        }
    }

    fn adpcm_block(len: usize, seed: u8) -> Vec<u8> {
        let mut v = vec![seed, 0, 10, 0];
        v.extend((0..len - 4).map(|i| (i as u8).wrapping_mul(seed | 1)));
        v
    }

    #[test]
    fn stereo_adpcm_roundtrip_with_odd_last_block() {
        let h = head(WaveFormat::Adpcm, 2, 3, 16, 9);
        let mut ch0 = adpcm_block(16, 1);
        ch0.extend(adpcm_block(16, 2));
        ch0.extend(adpcm_block(9, 3));
        let mut ch1 = adpcm_block(16, 4);
        ch1.extend(adpcm_block(16, 5));
        ch1.extend(adpcm_block(9, 6));
        let s = Strm {
            version: 0x100,
            head: h,
            channels: vec![ch0, ch1],
            last_stride: 9,
            data_padding: vec![0, 0],
            trailing: vec![],
        };
        let b = s.to_bytes();
        // last area: 2 * 9 = 18, padded to 20
        assert_eq!(u32_at(&b, 0x64) as usize, 8 + 2 * 2 * 16 + 20);
        let p = Strm::parse(&b).unwrap();
        assert_eq!(p, s);
        let pcm = p.decode().unwrap();
        assert_eq!(pcm[0].len(), p.head.sample_count as usize);
        assert_eq!(p.with_pcm(&pcm).unwrap().decode().unwrap(), pcm);
        let wav = p.to_wav().unwrap();
        assert_eq!(u16_at(&wav, 22), 2);
    }

    #[test]
    fn empty_stream() {
        let mut h = head(WaveFormat::Adpcm, 1, 1, 16, 16);
        h.block_count = 0;
        h.sample_count = 0;
        h.loop_flag = false;
        let s = Strm {
            version: 0x100,
            head: h,
            channels: vec![vec![]],
            last_stride: 0,
            data_padding: vec![],
            trailing: vec![0; 8],
        };
        let b = s.to_bytes();
        let p = Strm::parse(&b).unwrap();
        assert_eq!(p, s);
        assert_eq!(p.decode().unwrap(), vec![Vec::<i16>::new()]);
        p.to_wav().unwrap();
    }

    #[test]
    fn pcm16_reencode_exact_and_rejects_bad_fields() {
        let h = head(WaveFormat::Pcm16, 1, 2, 8, 6);
        let s = Strm {
            version: 0x100,
            head: h,
            channels: vec![(0..14u8).collect()],
            last_stride: 6,
            data_padding: vec![0, 0],
            trailing: vec![],
        };
        let b = s.to_bytes();
        let p = Strm::parse(&b).unwrap();
        assert_eq!(p.with_pcm(&p.decode().unwrap()).unwrap().to_bytes(), b);
        let mut bad = b.clone();
        bad[0x18 + 4] ^= 1;
        assert!(!Strm::parse(&bad).unwrap().head.rate_matches_timer());
        bad[0x18 + 6] = 0;
        bad[0x18 + 7] = 0;
        assert!(Strm::parse(&bad).is_err());
        let mut bad = b.clone();
        bad[0x18 + 12] ^= 1;
        assert!(Strm::parse(&bad).is_err());
    }
}
