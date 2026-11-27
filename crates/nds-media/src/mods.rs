//! Mobiclip movies (`MODS`, `.mods`), written by `AviToMobiclipDs` and played by
//! `libMobiclip` (`MO_*`).
//!
//! **Documented** (Mobiclip 1.0.1 / 1.2.2 `libMobiclip.h`, the `MO_*` man pages and
//! `QuickStart.pdf`): the stream holds a frame count, I-frames with frame numbers, a frame
//! rate in 8.24 fixed point, a width/height of at most 256x192 (multiples of 16), an audio
//! frequency of 8–48 kHz, a number of audio tracks, and per frame a number of audio packets
//! per track (packets of the tracks interleaved, 128 or 256 16-bit samples each). The audio
//! codecs are "Standard" (with a codebook), FastAudio (`-fa`), IMA-ADPCM (`-adpcm`) and PCM
//! (`-pcm`).
//!
//! **Inferred from the corpus** (and the SDK demo movies, whose encoding settings
//! QuickStart lists): the byte layout below.
//!
//! ```text
//! 0x00 "MODS"  0x04 tag "N1\n\0" / "N2\n\0" / "N3\n\0"
//! 0x08 u32 frame count        0x0C u32 width          0x10 u32 height
//! 0x14 u32 fps (8.24)         0x18 u16 audio codec    0x1A u16 audio tracks
//! 0x1C u32 audio frequency    0x20 u32 largest frame  0x24 u32 codebook offset (0 = none)
//! 0x28 u32 key-frame index offset                     0x2C u32 key-frame count
//! 0x30 u32 (N3 only; 0x4548 in every file)
//! frames: u16 audio packets per track, u16 n, 4*n payload bytes
//! codebook: 3124 bytes per track (codec 1 only)
//! index: key-frame count x (u32 frame number, u32 file offset of that frame)
//! ```
//!
//! Audio codec numbers follow the QuickStart table order: 0 none, 1 Standard, 2 FastAudio,
//! 3 IMA-ADPCM, 4 PCM (2 and 3 match the documented demo movies; 1 is the only codec with a
//! codebook; 4 holds 16 bits per sample). Every frame stores its audio packets inside the
//! payload, after the frame's video. This module keeps the payload opaque; [`crate::movie`]
//! decodes the video and audio through the `mobiclip` crate.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::bytes::*;
use crate::MediaError;
use serde_json::{json, Value};

/// Bytes of audio codebook per track in a codec-1 (Standard) movie.
pub const CODEBOOK_BYTES_PER_TRACK: usize = 3124;
/// Constant stored at 0x30 in every N3 movie in the corpus.
pub const N3_FIELD_VALUE: u32 = 0x4548;

/// One movie frame: audio packet count (per track) and the opaque payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModsFrame {
    pub audio_packets: u16,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mods {
    /// Bytes 4..8: `N1\n\0`, `N2\n\0` or `N3\n\0`.
    pub tag: [u8; 4],
    pub frame_count: u32,
    pub width: u32,
    pub height: u32,
    /// Frames per second in 8.24 fixed point (`MO_GetVideoFps`).
    pub fps_8_24: u32,
    pub audio_codec: u16,
    pub audio_tracks: u16,
    pub audio_rate: u32,
    pub largest_frame: u32,
    pub codebook_offset: u32,
    pub index_offset: u32,
    /// The extra N3 word at 0x30.
    pub n3_field: Option<u32>,
    pub frames: Vec<ModsFrame>,
    pub codebook: Vec<u8>,
    /// (frame number, file offset) for each I-frame.
    pub keyframes: Vec<(u32, u32)>,
    /// Bytes after the index (none in the corpus).
    pub trailing: Vec<u8>,
}

impl Mods {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= 0x30 && &d[..4] == b"MODS" && d[5] >= b'1' && d[5] <= b'9' && d[4] == b'N'
    }

    pub fn header_len(&self) -> usize {
        if self.n3_field.is_some() {
            0x34
        } else {
            0x30
        }
    }

    pub fn parse(d: &[u8]) -> Result<Self, MediaError> {
        need(d, 0, 0x30, "MODS header")?;
        if &d[..4] != b"MODS" {
            return Err(MediaError::BadMagic);
        }
        let tag: [u8; 4] = d[4..8].try_into().unwrap();
        let n3 = match &tag {
            b"N1\n\0" | b"N2\n\0" => false,
            b"N3\n\0" => true,
            _ => return Err(bad(format!("MODS: unknown tag {:02x?}", tag))),
        };
        let frame_count = le32(d, 8);
        let width = le32(d, 0x0C);
        let height = le32(d, 0x10);
        let fps_8_24 = le32(d, 0x14);
        let audio_codec = le16(d, 0x18);
        let audio_tracks = le16(d, 0x1A);
        let audio_rate = le32(d, 0x1C);
        let largest_frame = le32(d, 0x20);
        let codebook_offset = le32(d, 0x24);
        let index_offset = le32(d, 0x28);
        let key_count = le32(d, 0x2C) as usize;
        let mut o = 0x30;
        let n3_field = if n3 {
            need(d, 0x30, 4, "MODS N3 header")?;
            o = 0x34;
            Some(le32(d, 0x30))
        } else {
            None
        };
        if audio_codec > 4 {
            return Err(bad(format!("MODS: audio codec {audio_codec}")));
        }
        if (audio_codec == 0) != (audio_tracks == 0) || (audio_codec == 0) != (audio_rate == 0) {
            return Err(bad("MODS: audio codec/tracks/rate disagree"));
        }
        if (codebook_offset != 0) != (audio_codec == 1) {
            return Err(bad("MODS: codebook present iff codec 1"));
        }
        let index_offset_u = index_offset as usize;
        let data_end = if codebook_offset != 0 {
            codebook_offset as usize
        } else {
            index_offset_u
        };
        if data_end < o || index_offset_u < data_end {
            return Err(bad("MODS: section offsets out of order"));
        }
        need(d, index_offset_u, key_count * 8, "MODS key-frame index")?;
        // Every frame takes at least its 4-byte header: bound the reservation by the data.
        let cap = (frame_count as usize).min(d.len() / 4);
        let mut frames = Vec::with_capacity(cap);
        let mut offsets = Vec::with_capacity(cap);
        let mut largest = 0usize;
        while o < data_end {
            need(d, o, 4, "MODS frame header")?;
            let packets = le16(d, o);
            let len = le16(d, o + 2) as usize * 4;
            need(d, o + 4, len, "MODS frame payload")?;
            if o + 4 + len > data_end {
                return Err(bad(format!(
                    "MODS: frame {} overruns the frame area",
                    frames.len()
                )));
            }
            offsets.push(o as u32);
            largest = largest.max(4 + len);
            frames.push(ModsFrame {
                audio_packets: packets,
                payload: d[o + 4..o + 4 + len].to_vec(),
            });
            o += 4 + len;
        }
        if frames.len() != frame_count as usize {
            return Err(bad(format!(
                "MODS: {} frames stored, header says {frame_count}",
                frames.len()
            )));
        }
        if largest as u32 != largest_frame && frame_count != 0 {
            return Err(bad(format!(
                "MODS: largest frame {largest}, header says {largest_frame}"
            )));
        }
        if audio_codec == 0 && frames.iter().any(|f| f.audio_packets != 0) {
            return Err(bad("MODS: audio packets in a movie without audio"));
        }
        let codebook = d[data_end..index_offset_u].to_vec();
        if audio_codec == 1 && codebook.len() != CODEBOOK_BYTES_PER_TRACK * audio_tracks as usize {
            return Err(bad(format!(
                "MODS: codebook {} bytes for {audio_tracks} tracks",
                codebook.len()
            )));
        }
        let mut keyframes = Vec::with_capacity(key_count);
        for i in 0..key_count {
            let fno = le32(d, index_offset_u + 8 * i);
            let off = le32(d, index_offset_u + 8 * i + 4);
            if fno >= frame_count || offsets[fno as usize] != off {
                return Err(bad(format!(
                    "MODS: key frame {i} ({fno}, {off:#x}) is not a frame start"
                )));
            }
            if let Some(&(p, _)) = keyframes.last() {
                if fno <= p {
                    return Err(bad("MODS: key-frame index not increasing"));
                }
            }
            keyframes.push((fno, off));
        }
        if frame_count != 0 && keyframes.first().map(|k| k.0) != Some(0) {
            return Err(bad("MODS: first frame is not a key frame"));
        }
        let trailing = d[index_offset_u + key_count * 8..].to_vec();
        Ok(Mods {
            tag,
            frame_count,
            width,
            height,
            fps_8_24,
            audio_codec,
            audio_tracks,
            audio_rate,
            largest_frame,
            codebook_offset,
            index_offset,
            n3_field,
            frames,
            codebook,
            keyframes,
            trailing,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"MODS");
        v.extend_from_slice(&self.tag);
        for x in [self.frame_count, self.width, self.height, self.fps_8_24] {
            put32(&mut v, x);
        }
        put16(&mut v, self.audio_codec);
        put16(&mut v, self.audio_tracks);
        for x in [
            self.audio_rate,
            self.largest_frame,
            self.codebook_offset,
            self.index_offset,
        ] {
            put32(&mut v, x);
        }
        put32(&mut v, self.keyframes.len() as u32);
        if let Some(x) = self.n3_field {
            put32(&mut v, x);
        }
        for f in &self.frames {
            put16(&mut v, f.audio_packets);
            put16(&mut v, (f.payload.len() / 4) as u16);
            v.extend_from_slice(&f.payload);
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
        self.fps_8_24 as f64 / 16_777_216.0
    }

    pub fn duration_secs(&self) -> f64 {
        if self.fps_8_24 == 0 {
            0.0
        } else {
            self.frame_count as f64 / self.fps()
        }
    }

    pub fn audio_codec_name(&self) -> &'static str {
        match self.audio_codec {
            0 => "none",
            1 => "Standard (codebook)",
            2 => "FastAudio",
            3 => "IMA-ADPCM",
            4 => "PCM16",
            _ => "unknown",
        }
    }

    /// Total audio packets per track.
    pub fn audio_packets(&self) -> u64 {
        self.frames.iter().map(|f| u64::from(f.audio_packets)).sum()
    }

    /// Samples per audio packet that make the audio last as long as the video (128 or
    /// 256, the two documented sizes), or `None` when neither is within one frame.
    pub fn inferred_samples_per_packet(&self) -> Option<u32> {
        if self.audio_rate == 0 || self.fps_8_24 == 0 {
            return None;
        }
        let video = self.duration_secs();
        let tol = 1.5 / self.fps() + 256.0 / self.audio_rate as f64;
        [256u32, 128].into_iter().find(|&n| {
            let a = self.audio_packets() as f64 * n as f64 / self.audio_rate as f64;
            (a - video).abs() <= tol
        })
    }

    pub fn info(&self) -> Value {
        let spp = self.inferred_samples_per_packet();
        json!({
            "format": "MODS",
            "tag": String::from_utf8_lossy(&self.tag[..2]),
            "frames": self.frame_count,
            "width": self.width,
            "height": self.height,
            "fps": self.fps(),
            "fps_8_24": self.fps_8_24,
            "duration_s": self.duration_secs(),
            "keyframes": self.keyframes.len(),
            "keyframe_frames": self.keyframes.iter().map(|k| k.0).collect::<Vec<_>>(),
            "largest_frame": self.largest_frame,
            "audio": if self.audio_codec == 0 { Value::Null } else { json!({
                "codec": self.audio_codec,
                "codec_name": self.audio_codec_name(),
                "tracks": self.audio_tracks,
                "rate": self.audio_rate,
                "packets_per_track": self.audio_packets(),
                "samples_per_packet_inferred": spp,
                "duration_s": spp.map(|n| self.audio_packets() as f64 * n as f64 / self.audio_rate as f64),
                "codebook_bytes": self.codebook.len(),
            })},
            "within_documented_limits": self.width <= 256 && self.height <= 192
                && self.width.is_multiple_of(16) && self.height.is_multiple_of(16),
            "n3_field": self.n3_field,
            "trailing_bytes": self.trailing.len(),
        })
    }
}
