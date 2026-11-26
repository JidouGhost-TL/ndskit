//! RIFF files (`RIFF`): WAVE audio plus the engine-specific RIFF forms found on DS
//! cartridges (`MPIC`, `ANI2`, `MVI_`, ...), passed through chunk by chunk.
//!
//! **Published specifications:** the RIFF chunk structure and the WAVE `fmt `/`data`/`fact`
//! chunks from Microsoft/IBM "Multimedia Programming Interface and Data Specifications 1.0"
//! (1991); `WAVE_FORMAT_IMA_ADPCM` (0x0011) blocks from the IMA "Recommended Practices for
//! Enhancing Digital Audio Compatibility in Multimedia Systems" (3.00) as carried in WAVE by
//! Microsoft's "Multimedia Standards Update" (1994): per block and channel a 4-byte header
//! (`s16` first sample, `u8` step index, `u8` 0), then 4-byte groups per channel, low nibble
//! first, standard IMA step/index tables.
//!
//! The model keeps every chunk with its pad byte, plus any bytes after the RIFF size (ROM
//! padding) or a RIFF size that runs past the file (kept as `declared_size`), so the write
//! is exact. Linear PCM, IMA-ADPCM and Microsoft ADPCM (0x0002, same Microsoft document) WAVE
//! decode to 16-bit PCM; other WAVE codecs are listed but not decoded.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::bytes::*;
use crate::MediaError;
use formatkit_core::audio::{parse_wav, parse_wav_smpl_loops, ParsedWav, WavFmt, WavFormatTag};
use nds_snd_wave::adpcm::State;
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub id: [u8; 4],
    /// The declared chunk size (may exceed `data` for a truncated last chunk).
    pub size: u32,
    pub data: Vec<u8>,
    /// The pad byte after an odd-sized chunk, if present.
    pub pad: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Riff {
    pub declared_size: u32,
    pub form: [u8; 4],
    pub chunks: Vec<Chunk>,
    /// Bytes inside the declared size that do not make a whole chunk header.
    pub tail: Vec<u8>,
    /// Bytes after the declared RIFF size.
    pub trailing: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaveFmt {
    pub tag: u16,
    pub channels: u16,
    pub rate: u32,
    pub byte_rate: u32,
    pub block_align: u16,
    pub bits: u16,
    pub samples_per_block: Option<u16>,
}

fn id_str(id: &[u8; 4]) -> String {
    id.iter()
        .map(|&b| {
            if (0x20..0x7f).contains(&b) {
                b as char
            } else {
                '?'
            }
        })
        .collect()
}

impl Riff {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= 12 && &d[..4] == b"RIFF"
    }

    pub fn parse(d: &[u8]) -> Result<Self, MediaError> {
        if !Self::probe(d) {
            return Err(MediaError::BadMagic);
        }
        let declared_size = le32(d, 4);
        if declared_size < 4 {
            return Err(bad("RIFF: declared size does not cover the form type"));
        }
        let end = (8 + declared_size as usize).min(d.len());
        let form: [u8; 4] = d[8..12].try_into().unwrap();
        let mut chunks = Vec::new();
        let mut o = 12;
        while o + 8 <= end {
            let id: [u8; 4] = d[o..o + 4].try_into().unwrap();
            let size = le32(d, o + 4);
            let s = o + 8;
            let e = (s + size as usize).min(end);
            let mut c = Chunk {
                id,
                size,
                data: d[s..e].to_vec(),
                pad: None,
            };
            o = e;
            if (s + size as usize) <= end && size % 2 == 1 && o < end {
                c.pad = Some(d[o]);
                o += 1;
            }
            chunks.push(c);
        }
        if chunks.is_empty() && end > 12 {
            return Err(bad("RIFF: no chunks"));
        }
        let r = Riff {
            declared_size,
            form,
            chunks,
            tail: d[o..end].to_vec(),
            trailing: d[end..].to_vec(),
        };
        if r.is_wave() {
            let f = r.fmt().ok_or_else(|| bad("WAVE: no fmt chunk"))?;
            if f.channels == 0 || f.rate == 0 {
                return Err(bad("WAVE: zero channels or rate"));
            }
            if r.chunk(b"data").is_none() {
                return Err(bad("WAVE: no data chunk"));
            }
        }
        Ok(r)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        put32(&mut v, self.declared_size);
        v.extend_from_slice(&self.form);
        for c in &self.chunks {
            v.extend_from_slice(&c.id);
            put32(&mut v, c.size);
            v.extend_from_slice(&c.data);
            if let Some(p) = c.pad {
                v.push(p);
            }
        }
        v.extend_from_slice(&self.tail);
        v.extend_from_slice(&self.trailing);
        v
    }

    pub fn is_wave(&self) -> bool {
        &self.form == b"WAVE"
    }

    pub fn chunk(&self, id: &[u8; 4]) -> Option<&Chunk> {
        self.chunks.iter().find(|c| &c.id == id)
    }

    /// The declared size reaches past the end of the file.
    pub fn truncated(&self) -> bool {
        self.trailing.is_empty()
            && self
                .chunks
                .last()
                .is_some_and(|c| c.data.len() < c.size as usize)
    }

    pub fn fmt(&self) -> Option<WaveFmt> {
        let c = self.chunk(b"fmt ")?;
        let d = &c.data;
        (d.len() >= 16).then(|| WaveFmt {
            tag: le16(d, 0),
            channels: le16(d, 2),
            rate: le32(d, 4),
            byte_rate: le32(d, 8),
            block_align: le16(d, 12),
            bits: le16(d, 14),
            samples_per_block: (d.len() >= 20 && le16(d, 16) >= 2).then(|| le16(d, 18)),
        })
    }

    pub fn codec_name(tag: u16) -> &'static str {
        match WavFormatTag::from_raw(tag) {
            WavFormatTag::Pcm => "PCM",
            WavFormatTag::MsAdpcm => "MS-ADPCM",
            WavFormatTag::ImaAdpcm => "IMA-ADPCM",
            WavFormatTag::IeeeFloat => "IEEE float",
            WavFormatTag::Extensible | WavFormatTag::Other(_) => "other",
        }
    }

    /// Sample frames in the data chunk (from `fact` for compressed formats).
    pub fn sample_frames(&self) -> Option<u64> {
        let f = self.fmt()?;
        let data = self.chunk(b"data")?;
        match f.tag {
            1 if f.block_align != 0 => Some(data.data.len() as u64 / u64::from(f.block_align)),
            _ => self
                .chunk(b"fact")
                .filter(|c| c.data.len() >= 4)
                .map(|c| u64::from(le32(&c.data, 0))),
        }
    }

    /// `smpl` loops (start, end inclusive) as written by sample editors.
    pub fn loops(&self) -> Vec<(u32, u32)> {
        self.chunk(b"smpl")
            .and_then(|c| parse_wav_smpl_loops(&c.data).ok())
            .map(|loops| {
                loops
                    .into_iter()
                    .map(|l| (l.start_frame, l.end_frame - 1))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Decode linear PCM (8/16-bit), IMA-ADPCM or MS-ADPCM WAVE data to interleaved 16-bit
    /// samples.
    pub fn decode(&self) -> Result<(u32, u16, Vec<i16>), MediaError> {
        let f = self.fmt().ok_or_else(|| bad("WAVE: no fmt"))?;
        let data = &self
            .chunk(b"data")
            .ok_or_else(|| bad("WAVE: no data"))?
            .data;
        let ch = usize::from(f.channels);
        match (f.tag, f.bits) {
            (1, 8) | (1, 16) => {
                let bytes = self.to_bytes();
                let pcm = if let Ok(wav) = parse_wav(&bytes) {
                    wav.decode_pcm()
                } else {
                    let bytes_per_sample = usize::from(f.bits / 8);
                    let frame_bytes = ch * bytes_per_sample;
                    let aligned = &data[..data.len() / frame_bytes * frame_bytes];
                    ParsedWav {
                        fmt: WavFmt {
                            format_tag: WavFormatTag::Pcm,
                            channels: f.channels,
                            sample_rate: f.rate,
                            avg_bytes_per_sec: f.byte_rate,
                            block_align: (ch * bytes_per_sample) as u16,
                            bits_per_sample: f.bits,
                            extra: &[],
                        },
                        data: aligned,
                        fact_samples: None,
                        loops: Vec::new(),
                    }
                    .decode_pcm()
                }
                .map_err(|e| bad(format!("WAVE: {e}")))?;
                Ok((pcm.sample_rate(), pcm.channels(), pcm.into_samples()))
            }
            (0x11, 4) => {
                let ba = usize::from(f.block_align);
                let spb = usize::from(
                    f.samples_per_block
                        .ok_or_else(|| bad("IMA-ADPCM: no samples per block"))?,
                );
                if ba < 4 * ch || spb != (ba - 4 * ch) * 2 / ch + 1 {
                    return Err(bad("IMA-ADPCM: block align and samples per block disagree"));
                }
                let total = self.sample_frames().map(|n| n as usize);
                let mut out = Vec::new();
                for blk in data.chunks(ba) {
                    if blk.len() < 4 * ch {
                        break;
                    }
                    let mut st: Vec<State> = (0..ch)
                        .map(|c| State {
                            predictor: le16(blk, 4 * c) as i16,
                            index: blk[4 * c + 2].min(88),
                        })
                        .collect();
                    let mut chans: Vec<Vec<i16>> = st.iter().map(|s| vec![s.predictor]).collect();
                    let body = &blk[4 * ch..];
                    for (g, grp) in body.chunks(4).enumerate() {
                        let c = g % ch;
                        for &b in grp {
                            chans[c].push(st[c].step(b & 15));
                            chans[c].push(st[c].step(b >> 4));
                        }
                    }
                    let n = chans.iter().map(|v| v.len()).min().unwrap_or(0).min(spb);
                    for i in 0..n {
                        for c in &chans {
                            out.push(c[i]);
                        }
                    }
                }
                if let Some(t) = total {
                    out.truncate(t * ch);
                }
                Ok((f.rate, f.channels, out))
            }
            (2, 4) => self.decode_ms_adpcm(f, data),
            _ => Err(bad(format!(
                "WAVE: codec {:#x}/{} bits is not decoded",
                f.tag, f.bits
            ))),
        }
    }

    /// `WAVE_FORMAT_ADPCM` (Microsoft ADPCM, Multimedia Standards Update 1994): the
    /// coefficient pairs follow `wSamplesPerBlock` and `wNumCoef` in the fmt extension; each
    /// block starts with per-channel predictor index, delta, sample 1 and sample 2, outputs
    /// sample 2 then sample 1, then one nibble per sample (high nibble first, channels
    /// alternating).
    fn decode_ms_adpcm(&self, f: WaveFmt, data: &[u8]) -> Result<(u32, u16, Vec<i16>), MediaError> {
        const ADAPT: [i32; 16] = [
            230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230,
        ];
        let fmt = &self.chunk(b"fmt ").unwrap().data;
        if fmt.len() < 22 {
            return Err(bad("MS-ADPCM: no coefficient table"));
        }
        let spb = usize::from(le16(fmt, 18));
        let ncoef = usize::from(le16(fmt, 20));
        if fmt.len() < 22 + 4 * ncoef || ncoef == 0 {
            return Err(bad("MS-ADPCM: short coefficient table"));
        }
        let coef: Vec<(i32, i32)> = (0..ncoef)
            .map(|i| {
                (
                    i32::from(le16(fmt, 22 + 4 * i) as i16),
                    i32::from(le16(fmt, 24 + 4 * i) as i16),
                )
            })
            .collect();
        let ch = usize::from(f.channels);
        let ba = usize::from(f.block_align);
        if ch == 0 || ch > 2 || ba < 7 * ch || spb != (ba - 7 * ch) * 2 / ch + 2 {
            return Err(bad("MS-ADPCM: block align and samples per block disagree"));
        }
        let mut out = Vec::new();
        for blk in data.chunks(ba) {
            if blk.len() < 7 * ch {
                break;
            }
            let mut pred = Vec::new();
            let mut delta = Vec::new();
            let mut s1 = Vec::new();
            let mut s2 = Vec::new();
            for c in 0..ch {
                let p = usize::from(blk[c]);
                pred.push(
                    *coef
                        .get(p)
                        .ok_or_else(|| bad("MS-ADPCM: predictor index out of range"))?,
                );
                delta.push(i32::from(le16(blk, ch + 2 * c) as i16));
                s1.push(i32::from(le16(blk, 3 * ch + 2 * c) as i16));
                s2.push(i32::from(le16(blk, 5 * ch + 2 * c) as i16));
            }
            let start = out.len();
            out.extend(s2.iter().map(|&x| x as i16));
            out.extend(s1.iter().map(|&x| x as i16));
            let mut c = 0;
            for &b in &blk[7 * ch..] {
                for nib in [b >> 4, b & 15] {
                    let e = if nib >= 8 {
                        i32::from(nib) - 16
                    } else {
                        i32::from(nib)
                    };
                    let p = (s1[c] * pred[c].0 + s2[c] * pred[c].1) / 256;
                    let s = (p + e * delta[c]).clamp(-32768, 32767);
                    s2[c] = s1[c];
                    s1[c] = s;
                    delta[c] = (ADAPT[usize::from(nib)] * delta[c] / 256).max(16);
                    out.push(s as i16);
                    c = (c + 1) % ch;
                }
            }
            out.truncate(start + spb * ch);
        }
        if let Some(t) = self.sample_frames() {
            out.truncate(t as usize * ch);
        }
        Ok((f.rate, f.channels, out))
    }

    pub fn info(&self) -> Value {
        let mut v = json!({
            "format": "RIFF",
            "form": id_str(&self.form),
            "chunks": self.chunks.iter().map(|c| json!([id_str(&c.id), c.size])).collect::<Vec<_>>(),
            "declared_size": self.declared_size,
            "truncated": self.truncated(),
            "trailing_bytes": self.trailing.len(),
        });
        if let Some(f) = self.fmt() {
            let frames = self.sample_frames();
            v["wave"] = json!({
                "codec": f.tag, "codec_name": Self::codec_name(f.tag), "channels": f.channels, "rate": f.rate,
                "bits": f.bits, "block_align": f.block_align, "samples_per_block": f.samples_per_block,
                "sample_frames": frames, "duration_s": frames.map(|n| n as f64 / f.rate as f64),
                "loops": self.loops(),
            });
        }
        v
    }
}
