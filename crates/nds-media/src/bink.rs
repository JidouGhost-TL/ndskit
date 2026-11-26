//! RAD Game Tools Bink movies (`BIKi`, `.bik`).
//!
//! No official document is available here; the layout is **inferred from the corpus**
//! (889 distinct files, 31 titles, all revision `i`) and checked by identities on every
//! parse: the stored size is the file size less 8, the frame count is stored twice, the
//! frame table has frames+1 entries starting right after the header and ending at the
//! file size, the offsets never decrease and the largest frame matches the header.
//!
//! ```text
//! 0x00 "BIK" + revision byte          0x04 u32 file size - 8
//! 0x08 u32 frames   0x0C u32 largest frame bytes   0x10 u32 frames (again)
//! 0x14 u32 width    0x18 u32 height   0x1C u32 fps numerator   0x20 u32 fps denominator
//! 0x24 u32 video flags (0 in all but one file)     0x28 u32 audio tracks (0 or 1 here)
//! per track: u32 (a per-track size: 24960 .. 48000)
//! per track: u16 sample rate, u16 audio flags (0x1000 / 0x3000 / 0x5000 / 0x7000)
//! per track: u32 track id
//! frames+1 x u32 frame offsets; bit 0 set marks a key frame (always set on frame 0)
//! ```
//!
//! Some titles store movies zero-padded to a multiple of 512 bytes; the padding (fewer
//! than 512 zero bytes after the stored size) is kept in [`Bink::padding`].
//!
//! The video and audio codecs are proprietary and not decoded; the meaning of the audio
//! flag bits is not established from the data alone.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::bytes::*;
use crate::MediaError;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BinkTrack {
    pub field_a: u32,
    pub sample_rate: u16,
    pub flags: u16,
    pub id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bink {
    pub revision: u8,
    pub frame_count: u32,
    pub largest_frame: u32,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub video_flags: u32,
    pub tracks: Vec<BinkTrack>,
    /// The raw frame table (offsets with the key-frame bit).
    pub table: Vec<u32>,
    pub frames: Vec<Vec<u8>>,
    /// Zero bytes after the movie that pad the stored file to a multiple of
    /// [`PAD_UNIT`] bytes (0 when unpadded).
    pub padding: usize,
}

/// The unit padded movies are stored in.
pub const PAD_UNIT: usize = 512;

impl Bink {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= 44 && &d[..3] == b"BIK"
    }

    pub fn parse(d: &[u8]) -> Result<Self, MediaError> {
        need(d, 0, 44, "Bink header")?;
        if &d[..3] != b"BIK" {
            return Err(MediaError::BadMagic);
        }
        let revision = d[3];
        let full = d;
        let stored = le32(d, 4) as usize + 8;
        let padding = full.len().saturating_sub(stored);
        let padded = stored < full.len()
            && padding < PAD_UNIT
            && full.len().is_multiple_of(PAD_UNIT)
            && full[stored..].iter().all(|&b| b == 0);
        let d = if padded { &full[..stored] } else { full };
        let padding = if padded { padding } else { 0 };
        let f = |i: usize| le32(d, 4 + 4 * i);
        if f(0) as usize + 8 != d.len() {
            return Err(bad(format!(
                "Bink: stored size {} for a {}-byte file",
                f(0),
                d.len()
            )));
        }
        let (frame_count, largest_frame, frames2) = (f(1), f(2), f(3));
        if frame_count != frames2 {
            return Err(bad("Bink: frame counts differ"));
        }
        let (width, height, fps_num, fps_den, video_flags, ntracks) =
            (f(4), f(5), f(6), f(7), f(8), f(9) as usize);
        if fps_den == 0 || ntracks > 256 {
            return Err(bad("Bink: zero fps denominator or absurd track count"));
        }
        let mut o = 44;
        need(
            d,
            o,
            ntracks * 12 + (frame_count as usize + 1) * 4,
            "Bink tables",
        )?;
        let mut tracks = Vec::with_capacity(ntracks);
        for i in 0..ntracks {
            tracks.push(BinkTrack {
                field_a: le32(d, o + 4 * i),
                sample_rate: le16(d, o + 4 * ntracks + 4 * i),
                flags: le16(d, o + 4 * ntracks + 4 * i + 2),
                id: le32(d, o + 8 * ntracks + 4 * i),
            });
        }
        o += 12 * ntracks;
        let table: Vec<u32> = (0..=frame_count as usize)
            .map(|i| le32(d, o + 4 * i))
            .collect();
        let hend = o + 4 * table.len();
        let offs: Vec<usize> = table.iter().map(|&x| (x & !1) as usize).collect();
        if offs[0] != hend || *offs.last().unwrap() != d.len() {
            return Err(bad("Bink: frame table does not span the file"));
        }
        if table.last().unwrap() & 1 != 0 {
            return Err(bad("Bink: end offset has the key-frame bit"));
        }
        if offs.windows(2).any(|w| w[1] < w[0]) {
            return Err(bad("Bink: frame offsets decrease"));
        }
        let mut frames = Vec::with_capacity(frame_count as usize);
        let mut largest = 0;
        for w in offs.windows(2) {
            largest = largest.max(w[1] - w[0]);
            frames.push(d[w[0]..w[1]].to_vec());
        }
        if frame_count > 0 && largest as u32 != largest_frame {
            return Err(bad(format!(
                "Bink: largest frame {largest}, header says {largest_frame}"
            )));
        }
        Ok(Bink {
            revision,
            frame_count,
            largest_frame,
            width,
            height,
            fps_num,
            fps_den,
            video_flags,
            tracks,
            table,
            frames,
            padding,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"BIK");
        v.push(self.revision);
        let size_pos = v.len();
        put32(&mut v, 0);
        for x in [
            self.frame_count,
            self.largest_frame,
            self.frame_count,
            self.width,
            self.height,
            self.fps_num,
            self.fps_den,
            self.video_flags,
            self.tracks.len() as u32,
        ] {
            put32(&mut v, x);
        }
        for t in &self.tracks {
            put32(&mut v, t.field_a);
        }
        for t in &self.tracks {
            put16(&mut v, t.sample_rate);
            put16(&mut v, t.flags);
        }
        for t in &self.tracks {
            put32(&mut v, t.id);
        }
        for &x in &self.table {
            put32(&mut v, x);
        }
        for f in &self.frames {
            v.extend_from_slice(f);
        }
        let n = (v.len() - 8) as u32;
        v[size_pos..size_pos + 4].copy_from_slice(&n.to_le_bytes());
        v.resize(v.len() + self.padding, 0);
        v
    }

    pub fn fps(&self) -> f64 {
        self.fps_num as f64 / self.fps_den as f64
    }

    pub fn keyframes(&self) -> usize {
        self.table[..self.frame_count as usize]
            .iter()
            .filter(|&&x| x & 1 != 0)
            .count()
    }

    pub fn info(&self) -> Value {
        let mut v = json!({
            "format": "Bink",
            "revision": (self.revision as char).to_string(),
            "frames": self.frame_count,
            "width": self.width,
            "height": self.height,
            "fps": self.fps(),
            "fps_ratio": [self.fps_num, self.fps_den],
            "duration_s": self.frame_count as f64 / self.fps(),
            "keyframes": self.keyframes(),
            "largest_frame": self.largest_frame,
            "video_flags": self.video_flags,
            "audio_tracks": self.tracks.iter().map(|t| json!({
                "rate": t.sample_rate, "flags": format!("{:#06x}", t.flags), "id": t.id, "field_a": t.field_a,
            })).collect::<Vec<_>>(),
        });
        if self.padding > 0 {
            v["padding"] = json!(self.padding);
        }
        v
    }
}
