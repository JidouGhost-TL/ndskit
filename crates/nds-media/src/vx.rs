//! Actimagine VX movies (`VXDS`, `.vx`), written by `AviToDs` and played by `libVX`
//! (`VX_*`), the predecessor of Mobiclip.
//!
//! **Documented** (libVX 1.4.0.0 / 1.5.0.0 `libVX.h`, man pages and
//! `QuickStartForLibVX.pdf`): frame count, I-frames with frame numbers, frame rate in 16.16
//! fixed point, width/height (at most 256x192, multiples of 16), audio frequency, audio
//! track count, audio packets per track per frame of `VX_NB_SAMPLE_PER_SOUND_PACKET` = 128
//! 16-bit samples, an audio codebook (`.cbk`, "audio analysis") built by `AviToDs`.
//!
//! **Inferred from the corpus** and the libVX demo movies (whose source AVIs ship next to
//! them, giving the true frame count, rate and audio format):
//!
//! ```text
//! 0x00 "VXDS"          0x04 u32 frame count     0x08 u32 width     0x0C u32 height
//! 0x10 u32 fps (16.16) 0x14 u32 video quantizer (24..35; the mobiclip decoder reads it)
//! 0x18 u32 audio rate  0x1C u32 audio tracks    0x20 u32 largest frame
//! 0x24 u32 codebook offset (0 = no audio)       0x28 u32 key-frame index offset
//! 0x2C u32 key-frame count
//! frames: u16 n, then n bytes starting with u16 audio packets per track
//! codebook: 3124 bytes per track
//! index: key-frame count x (u32 frame number, u32 file offset)
//! ```
//!
//! The video and audio bitstreams inside a frame are not documented.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::bytes::*;
use crate::MediaError;
use serde_json::{json, Value};

pub const CODEBOOK_BYTES_PER_TRACK: usize = 3124;
/// `VX_NB_SAMPLE_PER_SOUND_PACKET` (libVX.h).
pub const SAMPLES_PER_PACKET: u32 = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VxFrame {
    /// The frame body after its u16 length; starts with the u16 audio packet count.
    pub body: Vec<u8>,
}

impl VxFrame {
    pub fn audio_packets(&self) -> u16 {
        if self.body.len() >= 2 {
            le16(&self.body, 0)
        } else {
            0
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vx {
    pub frame_count: u32,
    pub width: u32,
    pub height: u32,
    pub fps_16_16: u32,
    pub field_14: u32,
    pub audio_rate: u32,
    pub audio_tracks: u32,
    pub largest_frame: u32,
    pub codebook_offset: u32,
    pub index_offset: u32,
    pub frames: Vec<VxFrame>,
    pub codebook: Vec<u8>,
    pub keyframes: Vec<(u32, u32)>,
    pub trailing: Vec<u8>,
}

impl Vx {
    pub const HEADER_LEN: usize = 0x30;

    pub fn probe(d: &[u8]) -> bool {
        d.len() >= Self::HEADER_LEN && &d[..4] == b"VXDS"
    }

    pub fn parse(d: &[u8]) -> Result<Self, MediaError> {
        need(d, 0, Self::HEADER_LEN, "VXDS header")?;
        if &d[..4] != b"VXDS" {
            return Err(MediaError::BadMagic);
        }
        let f = |i: usize| le32(d, 4 + 4 * i);
        let (frame_count, width, height, fps_16_16, field_14) = (f(0), f(1), f(2), f(3), f(4));
        let (audio_rate, audio_tracks, largest_frame, codebook_offset, index_offset) =
            (f(5), f(6), f(7), f(8), f(9));
        let key_count = f(10) as usize;
        if (audio_rate == 0) != (audio_tracks == 0) || (audio_rate == 0) != (codebook_offset == 0) {
            return Err(bad("VXDS: audio rate/tracks/codebook disagree"));
        }
        let idx = index_offset as usize;
        let data_end = if codebook_offset != 0 {
            codebook_offset as usize
        } else {
            idx
        };
        if data_end < Self::HEADER_LEN || idx < data_end {
            return Err(bad("VXDS: section offsets out of order"));
        }
        need(d, idx, key_count * 8, "VXDS key-frame index")?;
        let mut o = Self::HEADER_LEN;
        // Every frame takes at least 4 bytes: bound the reservation by the data.
        let mut frames = Vec::with_capacity((frame_count as usize).min(d.len() / 4));
        let mut offsets = Vec::new();
        let mut largest = 0;
        while o < data_end {
            need(d, o, 2, "VXDS frame length")?;
            let n = le16(d, o) as usize;
            if o + 2 + n > data_end {
                return Err(bad(format!(
                    "VXDS: frame {} overruns the frame area",
                    frames.len()
                )));
            }
            if n < 2 {
                return Err(bad("VXDS: frame shorter than its audio packet count"));
            }
            offsets.push(o as u32);
            largest = largest.max(n + 2);
            frames.push(VxFrame {
                body: d[o + 2..o + 2 + n].to_vec(),
            });
            o += 2 + n;
        }
        if frames.len() != frame_count as usize {
            return Err(bad(format!(
                "VXDS: {} frames stored, header says {frame_count}",
                frames.len()
            )));
        }
        if largest as u32 != largest_frame && frame_count != 0 {
            return Err(bad(format!(
                "VXDS: largest frame {largest}, header says {largest_frame}"
            )));
        }
        if audio_tracks == 0 && frames.iter().any(|f| f.audio_packets() != 0) {
            return Err(bad("VXDS: audio packets in a movie without audio"));
        }
        let codebook = d[data_end..idx].to_vec();
        if codebook.len() != CODEBOOK_BYTES_PER_TRACK * audio_tracks as usize {
            return Err(bad(format!(
                "VXDS: codebook {} bytes for {audio_tracks} tracks",
                codebook.len()
            )));
        }
        let mut keyframes = Vec::with_capacity(key_count);
        for i in 0..key_count {
            let fno = le32(d, idx + 8 * i);
            let off = le32(d, idx + 8 * i + 4);
            if fno >= frame_count || offsets[fno as usize] != off {
                return Err(bad(format!(
                    "VXDS: key frame {i} ({fno}, {off:#x}) is not a frame start"
                )));
            }
            if keyframes.last().is_some_and(|&(p, _)| fno <= p) {
                return Err(bad("VXDS: key-frame index not increasing"));
            }
            keyframes.push((fno, off));
        }
        if frame_count != 0 && keyframes.first().map(|k| k.0) != Some(0) {
            return Err(bad("VXDS: first frame is not a key frame"));
        }
        Ok(Vx {
            frame_count,
            width,
            height,
            fps_16_16,
            field_14,
            audio_rate,
            audio_tracks,
            largest_frame,
            codebook_offset,
            index_offset,
            frames,
            codebook,
            keyframes,
            trailing: d[idx + key_count * 8..].to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"VXDS");
        for x in [
            self.frame_count,
            self.width,
            self.height,
            self.fps_16_16,
            self.field_14,
            self.audio_rate,
            self.audio_tracks,
            self.largest_frame,
            self.codebook_offset,
            self.index_offset,
            self.keyframes.len() as u32,
        ] {
            put32(&mut v, x);
        }
        for f in &self.frames {
            put16(&mut v, f.body.len() as u16);
            v.extend_from_slice(&f.body);
        }
        v.extend_from_slice(&self.codebook);
        for &(a, b) in &self.keyframes {
            put32(&mut v, a);
            put32(&mut v, b);
        }
        v.extend_from_slice(&self.trailing);
        v
    }

    pub fn fps(&self) -> f64 {
        self.fps_16_16 as f64 / 65536.0
    }

    pub fn duration_secs(&self) -> f64 {
        if self.fps_16_16 == 0 {
            0.0
        } else {
            self.frame_count as f64 / self.fps()
        }
    }

    pub fn audio_packets(&self) -> u64 {
        self.frames
            .iter()
            .map(|f| u64::from(f.audio_packets()))
            .sum()
    }

    pub fn info(&self) -> Value {
        json!({
            "format": "VXDS",
            "frames": self.frame_count,
            "width": self.width,
            "height": self.height,
            "fps": self.fps(),
            "fps_16_16": self.fps_16_16,
            "duration_s": self.duration_secs(),
            "keyframes": self.keyframes.len(),
            "keyframe_frames": self.keyframes.iter().map(|k| k.0).collect::<Vec<_>>(),
            "largest_frame": self.largest_frame,
            "field_0x14": self.field_14,
            "audio": if self.audio_tracks == 0 { Value::Null } else { json!({
                "codec": "VX (codebook)",
                "tracks": self.audio_tracks,
                "rate": self.audio_rate,
                "packets_per_track": self.audio_packets(),
                "samples_per_packet": SAMPLES_PER_PACKET,
                "duration_s": self.audio_packets() as f64 * SAMPLES_PER_PACKET as f64 / self.audio_rate as f64,
                "codebook_bytes": self.codebook.len(),
            })},
            "within_documented_limits": self.width <= 256 && self.height <= 192
                && self.width.is_multiple_of(16) && self.height.is_multiple_of(16),
            "trailing_bytes": self.trailing.len(),
        })
    }
}
