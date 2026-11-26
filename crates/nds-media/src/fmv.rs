//! `FMV!` movie containers (`.fmv`).
//!
//! The layout comes from the engine's own movie opener and chunk reader in our decompiles
//! (the opener reads a 30-byte header, compares the `FMV!` signature, accepts version
//! `0x113` or `0x112`, then reads the optional audio-track table; the reader pulls
//! `{tag, size}` chunk headers in a loop), and was checked on every corpus file.
//!
//! ```text
//! 0x00 "FMV!"            0x04 u16 version (0x113, 0x112)   0x06 u16 header size (30)
//! 0x08 u16 width         0x0A u16 height                   0x0C u32 frame count
//! 0x10 u32 (kept)        0x14 u16 audio parameter          0x16 u32 flags
//! 0x1A u32 (kept)
//! flags & 4: u16 track count follows (and the track table is present)
//! flags & 2: track table, `count` x { u32 rate, u8, u8, u8, u8 } (one track when
//!            only bit 1 is set)
//! then a chunk stream to the end of the file: { 4-byte tag, u32 payload size, payload }
//! ```
//!
//! The engine dispatches chunks on the tag's third byte: `V` chunks are video (`FMVk` key
//! frames, `FMVd` frames, `FMVn` empty frames), `A` chunks are audio (`FMA` plus the
//! track byte). The parser keeps every chunk verbatim, whatever its tag, and requires
//! the stream to end exactly at the end of the file. The audio and video codecs are not
//! decoded.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::bytes::*;
use crate::MediaError;
use formatkit_layout::{
    pack_chunk_stream, parse_chunk_stream, ChunkInput, ChunkSizeMode, ChunkStreamSpec,
    IntFieldSpec, PackPolicy,
};
use serde_json::{json, Value};

pub const MAGIC: &[u8; 4] = b"FMV!";
/// The fixed header the opener reads.
pub const HEADER_SIZE: u16 = 30;
/// Versions the opener accepts.
pub const VERSIONS: [u16; 2] = [0x113, 0x112];
const FLAG_TRACK_TABLE: u32 = 2;
const FLAG_TRACK_COUNT: u32 = 4;
/// Upper bound on chunks (the largest corpus movie has about 23,000).
const MAX_CHUNKS: usize = 1 << 22;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FmvTrack {
    pub rate: u32,
    pub bytes: [u8; 4],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FmvChunk {
    pub tag: [u8; 4],
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fmv {
    pub version: u16,
    pub width: u16,
    pub height: u16,
    pub frame_count: u32,
    pub field_10: u32,
    pub audio_param: u16,
    pub flags: u32,
    pub field_1a: u32,
    /// The stored track count (present when `flags & 4`).
    pub track_count: Option<u16>,
    pub tracks: Vec<FmvTrack>,
    pub chunks: Vec<FmvChunk>,
}

fn stream_spec(start: usize) -> ChunkStreamSpec {
    ChunkStreamSpec::new(
        start,
        8,
        IntFieldSpec::u32_le(4),
        ChunkSizeMode::PayloadOnly,
        MAX_CHUNKS,
    )
    .with_tag(0, 4)
}

impl Fmv {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= HEADER_SIZE as usize
            && d.starts_with(MAGIC)
            && VERSIONS.contains(&le16(d, 4))
            && le16(d, 6) == HEADER_SIZE
    }

    pub fn parse(d: &[u8]) -> Result<Self, MediaError> {
        need(d, 0, HEADER_SIZE as usize, "FMV! header")?;
        if !d.starts_with(MAGIC) {
            return Err(MediaError::BadMagic);
        }
        let version = le16(d, 4);
        if !VERSIONS.contains(&version) {
            return Err(bad(format!("FMV!: version {version:#x} is not 0x113 or 0x112")));
        }
        if le16(d, 6) != HEADER_SIZE {
            return Err(bad(format!("FMV!: header size {} is not 30", le16(d, 6))));
        }
        let flags = le32(d, 0x16);
        let mut pos = HEADER_SIZE as usize;
        let mut track_count = None;
        let mut n = usize::from(flags & FLAG_TRACK_TABLE != 0);
        if flags & FLAG_TRACK_COUNT != 0 {
            need(d, pos, 2, "FMV! track count")?;
            let c = le16(d, pos);
            track_count = Some(c);
            n = c as usize;
            pos += 2;
        }
        let mut tracks = Vec::new();
        if flags & (FLAG_TRACK_TABLE | FLAG_TRACK_COUNT) != 0 {
            need(d, pos, 8 * n, "FMV! track table")?;
            for i in 0..n {
                let o = pos + 8 * i;
                tracks.push(FmvTrack {
                    rate: le32(d, o),
                    bytes: [d[o + 4], d[o + 5], d[o + 6], d[o + 7]],
                });
            }
            pos += 8 * n;
        }
        let entries = parse_chunk_stream(d, &stream_spec(pos))
            .map_err(|e| bad(format!("FMV! chunk stream: {e}")))?;
        let mut chunks = Vec::with_capacity(entries.len());
        for e in &entries {
            let payload = e
                .payload(d)
                .ok_or_else(|| bad("FMV!: chunk payload out of range"))?;
            let mut tag = [0u8; 4];
            tag.copy_from_slice(&e.tag);
            chunks.push(FmvChunk {
                tag,
                payload: payload.to_vec(),
            });
        }
        Ok(Fmv {
            version,
            width: le16(d, 8),
            height: le16(d, 0xA),
            frame_count: le32(d, 0xC),
            field_10: le32(d, 0x10),
            audio_param: le16(d, 0x14),
            flags,
            field_1a: le32(d, 0x1A),
            track_count,
            tracks,
            chunks,
        })
    }

    fn header(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(32 + 8 * self.tracks.len());
        v.extend_from_slice(MAGIC);
        put16(&mut v, self.version);
        put16(&mut v, HEADER_SIZE);
        put16(&mut v, self.width);
        put16(&mut v, self.height);
        put32(&mut v, self.frame_count);
        put32(&mut v, self.field_10);
        put16(&mut v, self.audio_param);
        put32(&mut v, self.flags);
        put32(&mut v, self.field_1a);
        if let Some(c) = self.track_count {
            put16(&mut v, c);
        }
        for t in &self.tracks {
            put32(&mut v, t.rate);
            v.extend_from_slice(&t.bytes);
        }
        v
    }

    /// Serialize; fails only when the track table disagrees with the flags.
    pub fn try_to_bytes(&self) -> Result<Vec<u8>, MediaError> {
        let want = match (self.flags & FLAG_TRACK_COUNT != 0, self.track_count) {
            (true, Some(c)) => c as usize,
            (false, None) => usize::from(self.flags & FLAG_TRACK_TABLE != 0),
            _ => return Err(bad("FMV!: track count present without flag 4 (or missing)")),
        };
        if self.tracks.len() != want {
            return Err(bad("FMV!: track table length disagrees with the header"));
        }
        let head = self.header();
        let inputs: Vec<ChunkInput> = self
            .chunks
            .iter()
            .map(|c| ChunkInput {
                tag: &c.tag,
                payload: &c.payload,
                header_template: None,
                trailer: None,
            })
            .collect();
        pack_chunk_stream(&stream_spec(head.len()), &PackPolicy::TIGHT, &head, &inputs)
            .map_err(|e| bad(format!("FMV! chunk stream: {e}")))
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        self.try_to_bytes().unwrap_or_default()
    }

    /// Chunk counts by kind: (key frames, frames, empty frames, audio, other).
    pub fn chunk_counts(&self) -> [usize; 5] {
        let mut n = [0usize; 5];
        for c in &self.chunks {
            let k = match (c.tag[2], c.tag[3]) {
                (b'V', b'k') => 0,
                (b'V', b'd') => 1,
                (b'V', b'n') => 2,
                (b'A', _) => 3,
                _ => 4,
            };
            n[k] += 1;
        }
        n
    }

    pub fn info(&self) -> Value {
        let [key, frames, empty, audio, other] = self.chunk_counts();
        json!({
            "format": "FMV!",
            "version": self.version,
            "size": [self.width, self.height],
            "frames": self.frame_count,
            "field_10": self.field_10,
            "audio_param": self.audio_param,
            "flags": self.flags,
            "field_1a": self.field_1a,
            "tracks": self.tracks.iter().map(|t| json!({"rate": t.rate, "bytes": t.bytes})).collect::<Vec<_>>(),
            "chunks": self.chunks.len(),
            "key_frames": key,
            "video_frames": frames,
            "empty_frames": empty,
            "audio_chunks": audio,
            "other_chunks": other,
        })
    }
}
