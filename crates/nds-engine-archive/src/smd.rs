//! `smdl` (`.smd`) songs and `sedl` (`.sed`) sound-effect sequences: the sequence files
//! of the sound engine whose wave banks are [`crate::swdl`].
//!
//! Both are typed from the engine's loaders in our decompiles. A shared header check
//! reads the first word big-endian and compares it with the file's tag, requires
//! `u16 @ +0x0C` to be `0x0415` and returns `u16 @ +0x0E` as the file id. Chunks have
//! the [`crate::swdl`] shape (`tag[4]`, `u32` word, `u32` whose low byte is the
//! alignment, `u32` payload size, payload, padding) and every walker moves to
//! `chunk + align_up(0x10 + size, align)`.
//!
//! - **`smdl`**: the song loader walks chunks from `+0x40` until it finds the `song`
//!   chunk with the requested number (`s16` at its payload); the track collector then
//!   starts at that payload `+ 0x30` and walks `trk ` / `bnkl` chunks until `eoc `,
//!   recording each `trk ` payload. Every corpus file has exactly one `song` chunk at
//!   `+0x40` with a 0x30-byte block and a size word the walker never steps by
//!   (`0xFFFFFFB0`), so it is kept as 0x40 stored bytes.
//!
//! ```text
//! 0x00 'smdl'  u32 0  u32 file_size  u16 0x0415  u16 id   0x10..0x40 header (name at 0x20)
//! 0x40 'song' chunk header + 0x30-byte song block
//! 0x80 chunks: 'trk ' ... until 'eoc ' (size 0), ending the file
//! ```
//!
//! - **`sedl`**: the loader keeps the slot count `u16 @ +0x30` and, when `u8 @ +0x35` is
//!   not zero, walks file-level chunks from `+0x40` until `eod `, recording the payloads
//!   of `seq `, `mcrl` and `bnkl` (same step rule). With `+0x35 == 0` (the table variant)
//!   `+0x40` holds `count` `u16` track offsets (0 = empty slot); each track is a
//!   0x30-byte header the player reads fields of, then chunks from `track + 0x30` until
//!   `eoc `. In the corpus the table is padded to 16 bytes, the tracks follow in table
//!   order and tile the file up to `file_size`. In the chunk-list variant the `seq `
//!   payload holds exactly that table, offsets relative to the payload, its tracks
//!   tiling the payload; `mcrl`/`bnkl` stay opaque.
//!
//! ```text
//! 0x00 'sedl'  u32 0  u32 file_size  u16 0x0415  u16 id   0x10..0x40 header (count at 0x30)
//! table variant (+0x35 == 0):
//! 0x40 u16 offsets[count]  pad
//!      per track: 0x30-byte header, chunks until 'eoc '
//! chunk-list variant (+0x35 != 0):
//! 0x40 chunks: 'seq ' (table + tracks as above, relative to the payload), 'mcrl',
//!      'bnkl', ... until 'eod ' (size 0)
//! ```
//!
//! Chunk padding is not zero in most corpus files, so each chunk keeps its pad bytes.
//! Bytes after `file_size` (some objects are a `sedl` with further sound files packed
//! behind it) are kept as [`Sedl::tail`]. Payloads stay opaque.

#[allow(unused_imports)]
use crate::prelude::*;

use crate::swdl::Chunk;
use crate::{align, err, u16le, u32le, ArchiveError, Result};

pub const SMDL: &[u8; 4] = b"smdl";
pub const SEDL: &[u8; 4] = b"sedl";
pub const VERSION: u16 = 0x0415;
pub const EOC: &[u8; 4] = b"eoc ";
pub const EOD: &[u8; 4] = b"eod ";
pub const SEQ: &[u8; 4] = b"seq ";
const HEADER: usize = 0x40;
const SONG: usize = 0x40;
const TRACK_HEADER: usize = 0x30;
const MAX_CHUNKS: usize = 4096;
const MAX_SLOTS: usize = 4096;

/// Chunks from `o` until `eoc ` (inclusive) within `d[..lim]`; returns them and the end.
fn read_chunks(d: &[u8], o: usize, lim: usize, what: &str) -> Result<(Vec<Chunk>, Chunk, usize)> {
    read_chunks_until(d, o, lim, what, EOC)
}

/// Chunks from `o` until the empty `stop` chunk (inclusive) within `d[..lim]`.
fn read_chunks_until(
    d: &[u8],
    mut o: usize,
    lim: usize,
    what: &str,
    stop: &[u8; 4],
) -> Result<(Vec<Chunk>, Chunk, usize)> {
    let mut chunks = Vec::new();
    loop {
        if chunks.len() > MAX_CHUNKS {
            return err(format!("{what}: too many chunks"));
        }
        if o + 16 > lim {
            return err(format!("{what}: chunk header past the end (no 'eoc ')"));
        }
        let tag: [u8; 4] = d[o..o + 4].try_into().unwrap();
        let align_field = u32le(d, o + 8)?;
        let step = (align_field & 0xff) as usize;
        if !step.is_power_of_two() {
            return err(format!("{what}: chunk alignment {step}"));
        }
        let size = u32le(d, o + 0xC)? as usize;
        let pay_end = (o + 16)
            .checked_add(size)
            .filter(|&e| e <= lim)
            .ok_or_else(|| ArchiveError(format!("{what}: chunk payload past the end")))?;
        let next = o + align(16 + size, step);
        if next > lim {
            return err(format!("{what}: chunk alignment runs past the end"));
        }
        let c = Chunk {
            tag,
            word: u32le(d, o + 4)?,
            align: align_field,
            payload: d[o + 16..pay_end].to_vec(),
            pad: d[pay_end..next].to_vec(),
        };
        if &tag == stop {
            if size != 0 {
                return err(format!("{what}: end chunk is not empty"));
            }
            return Ok((chunks, c, next));
        }
        if !tag.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
            return err(format!("{what}: chunk tag is not printable"));
        }
        chunks.push(c);
        o = next;
    }
}

fn write_chunks<'a>(
    out: &mut Vec<u8>,
    cs: impl Iterator<Item = &'a Chunk>,
    what: &str,
) -> Result<()> {
    for c in cs {
        let step = (c.align & 0xff) as usize;
        if !step.is_power_of_two()
            || align(16 + c.payload.len(), step) != 16 + c.payload.len() + c.pad.len()
        {
            return err(format!(
                "{what}: chunk padding does not reach the alignment"
            ));
        }
        out.extend_from_slice(&c.tag);
        out.extend_from_slice(&c.word.to_le_bytes());
        out.extend_from_slice(&c.align.to_le_bytes());
        out.extend_from_slice(&(c.payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&c.payload);
        out.extend_from_slice(&c.pad);
    }
    Ok(())
}

/// The shared 0x40-byte file header.
fn check_header(d: &[u8], tag: &[u8; 4], what: &str) -> Result<usize> {
    if d.len() < HEADER || !d.starts_with(tag) {
        return err(format!("not a {what} file"));
    }
    if u16le(d, 0xC)? != VERSION {
        return err(format!("{what}: version {:#06x}", u16le(d, 0xC)?));
    }
    let size = u32le(d, 8)? as usize;
    if size < HEADER || size > d.len() {
        return err(format!("{what}: file size field {size:#x} out of range"));
    }
    Ok(size)
}

fn write_header(out: &mut Vec<u8>, tag: &[u8; 4], reserved: u32, id: u16, header: &[u8]) {
    out.extend_from_slice(tag);
    out.extend_from_slice(&reserved.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(header);
}

fn name_of(header: &[u8]) -> String {
    let n = &header[0x10..0x20];
    let n = n.split(|&b| b == 0).next().unwrap_or(&[]);
    String::from_utf8_lossy(n).into_owned()
}

/// An `smdl` song.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Smdl {
    /// `u32 @ +0x04` (0 in the corpus).
    pub reserved: u32,
    /// `u16 @ +0x0E`, returned by the header check.
    pub id: u16,
    /// `0x10..0x40` as stored.
    pub header: Vec<u8>,
    /// The `song` chunk at `+0x40`: its 16-byte header and 0x30-byte block, as stored.
    pub song: Vec<u8>,
    /// The track chunks before `eoc `.
    pub chunks: Vec<Chunk>,
    pub end: Chunk,
}

impl Smdl {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= HEADER + SONG + 16 && d.starts_with(SMDL)
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return err("not an smdl song");
        }
        let size = check_header(d, SMDL, "smdl")?;
        if size != d.len() {
            return err("smdl: file size field does not match");
        }
        if &d[HEADER..HEADER + 4] != b"song" {
            return err("smdl: no 'song' chunk at +0x40");
        }
        let (chunks, end, next) = read_chunks(d, HEADER + SONG, d.len(), "smdl")?;
        if next != d.len() {
            return err("smdl: bytes after 'eoc '");
        }
        Ok(Self {
            reserved: u32le(d, 4)?,
            id: u16le(d, 0xE)?,
            header: d[0x10..HEADER].to_vec(),
            song: d[HEADER..HEADER + SONG].to_vec(),
            chunks,
            end,
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        if self.header.len() != HEADER - 0x10 || self.song.len() != SONG {
            return err("smdl: header or song block has the wrong size");
        }
        let mut out = Vec::new();
        write_header(&mut out, SMDL, self.reserved, self.id, &self.header);
        out.extend_from_slice(&self.song);
        write_chunks(
            &mut out,
            self.chunks.iter().chain(core::iter::once(&self.end)),
            "smdl",
        )?;
        let n = out.len() as u32;
        out[8..12].copy_from_slice(&n.to_le_bytes());
        Ok(out)
    }

    /// The file name in the header (`0x20..0x30`).
    pub fn name(&self) -> String {
        name_of(&self.header)
    }

    /// The song number (`s16` at the start of the song block).
    pub fn song_number(&self) -> i16 {
        i16::from_le_bytes([self.song[16], self.song[17]])
    }
}

/// One `sedl` track: its 0x30-byte header and chunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub header: Vec<u8>,
    pub chunks: Vec<Chunk>,
    pub end: Chunk,
}

/// The file-level chunks of the chunk-list `sedl` variant (`u8 @ +0x35` set).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SedlChunks {
    /// The chunks before `eod `, in file order. The `seq ` chunk (at [`Self::seq`]) keeps
    /// its header fields and padding here, but its payload is held as the file's
    /// `slots`/`gap`/`tracks` and is empty in this list.
    pub chunks: Vec<Chunk>,
    /// Index of the `seq ` chunk in [`Self::chunks`].
    pub seq: usize,
    /// The closing `eod ` chunk.
    pub end: Chunk,
}

/// An `sedl` sound-effect sequence file: the offset-table variant, or the chunk-list
/// variant whose `seq ` chunk carries the same table ([`Sedl::chunks`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sedl {
    pub reserved: u32,
    pub id: u16,
    /// `0x10..0x40` as stored (slot count at `+0x30`, mode byte at `+0x35`).
    pub header: Vec<u8>,
    /// Which table slots hold a track (`false` = offset 0).
    pub slots: Vec<bool>,
    /// Bytes between the offset table and the first track.
    pub gap: Vec<u8>,
    /// The tracks, in table order.
    pub tracks: Vec<Track>,
    /// The chunk-list variant's file-level chunks; `None` for the table variant.
    pub chunks: Option<SedlChunks>,
    /// Bytes after `file_size`.
    pub tail: Vec<u8>,
}

/// The offset table at `d[base..]` (offsets relative to the start of `d`) and its
/// tracks, which must tile `d[..end]`. Returns `(slots, gap, tracks)`.
#[allow(clippy::type_complexity)]
fn read_table(
    d: &[u8],
    base: usize,
    n: usize,
    end: usize,
) -> Result<(Vec<bool>, Vec<u8>, Vec<Track>)> {
    if n == 0 || n > MAX_SLOTS {
        return err(format!("sedl: slot count {n}"));
    }
    let tab_end = base + 2 * n;
    if tab_end > end {
        return err("sedl: offset table past the end");
    }
    let offs: Vec<usize> = (0..n)
        .map(|k| u16le(d, base + 2 * k).map(usize::from))
        .collect::<Result<_>>()?;
    let live: Vec<usize> = offs.iter().copied().filter(|&o| o != 0).collect();
    let Some(&first) = live.first() else {
        return err("sedl: no tracks");
    };
    if first < tab_end {
        return err("sedl: first track inside the offset table");
    }
    let mut tracks = Vec::with_capacity(live.len());
    let mut pos = first;
    for &o in &live {
        if o != pos {
            return err("sedl: tracks are not contiguous in table order");
        }
        if o + TRACK_HEADER > end {
            return err("sedl: track header past the end");
        }
        let (chunks, cend, next) = read_chunks(d, o + TRACK_HEADER, end, "sedl")?;
        tracks.push(Track {
            header: d[o..o + TRACK_HEADER].to_vec(),
            chunks,
            end: cend,
        });
        pos = next;
    }
    if pos != end {
        return err("sedl: tracks do not end at the table's end");
    }
    Ok((
        offs.iter().map(|&o| o != 0).collect(),
        d[tab_end..first].to_vec(),
        tracks,
    ))
}

impl Sedl {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= HEADER + 2 && d.starts_with(SEDL)
    }

    pub fn parse(d: &[u8]) -> Result<Self> {
        if !Self::probe(d) {
            return err("not an sedl file");
        }
        let size = check_header(d, SEDL, "sedl")?;
        let n = u16le(d, 0x30)? as usize;
        let (slots, gap, tracks, chunks) = if d[0x35] == 0 {
            let (slots, gap, tracks) = read_table(d, HEADER, n, size)?;
            (slots, gap, tracks, None)
        } else {
            let (mut list, end, next) = read_chunks_until(d, HEADER, size, "sedl", EOD)?;
            if next != size {
                return err("sedl: 'eod ' does not end at the file size");
            }
            let mut seqs = list
                .iter()
                .enumerate()
                .filter(|(_, c)| &c.tag == SEQ)
                .map(|(k, _)| k);
            let (Some(seq), None) = (seqs.next(), seqs.next()) else {
                return err("sedl: chunk list needs exactly one 'seq ' chunk");
            };
            let payload = core::mem::take(&mut list[seq].payload);
            let (slots, gap, tracks) = read_table(&payload, 0, n, payload.len())?;
            (
                slots,
                gap,
                tracks,
                Some(SedlChunks {
                    chunks: list,
                    seq,
                    end,
                }),
            )
        };
        Ok(Self {
            reserved: u32le(d, 4)?,
            id: u16le(d, 0xE)?,
            header: d[0x10..HEADER].to_vec(),
            slots,
            gap,
            tracks,
            chunks,
            tail: d[size..].to_vec(),
        })
    }

    /// The offset table and tracks as stored at `base` of their buffer (offsets relative
    /// to the buffer start).
    fn table_bytes(&self, base: usize) -> Result<Vec<u8>> {
        let mut body = Vec::new();
        let mut offs = Vec::with_capacity(self.tracks.len());
        let start = base + 2 * self.slots.len() + self.gap.len();
        for t in &self.tracks {
            if t.header.len() != TRACK_HEADER {
                return err("sedl: track header must be 0x30 bytes");
            }
            let o = start + body.len();
            offs.push(
                u16::try_from(o)
                    .map_err(|_| ArchiveError("sedl: track offset over 0xFFFF".into()))?,
            );
            body.extend_from_slice(&t.header);
            write_chunks(
                &mut body,
                t.chunks.iter().chain(core::iter::once(&t.end)),
                "sedl",
            )?;
        }
        let mut out = Vec::new();
        let mut it = offs.into_iter();
        for &s in &self.slots {
            let o = if s { it.next().unwrap_or(0) } else { 0 };
            out.extend_from_slice(&o.to_le_bytes());
        }
        out.extend_from_slice(&self.gap);
        out.extend_from_slice(&body);
        Ok(out)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        if self.header.len() != HEADER - 0x10 || (self.header[0x25] != 0) != self.chunks.is_some() {
            return err("sedl: header block must be 0x30 bytes with the mode byte of its variant");
        }
        if self.slots.len()
            != usize::from(u16::from_le_bytes([self.header[0x20], self.header[0x21]]))
            || self.slots.iter().filter(|&&s| s).count() != self.tracks.len()
        {
            return err("sedl: slot table does not match the header count and the tracks");
        }
        let mut out = Vec::new();
        write_header(&mut out, SEDL, self.reserved, self.id, &self.header);
        match &self.chunks {
            None => out.extend_from_slice(&self.table_bytes(HEADER)?),
            Some(c) => {
                if c.chunks
                    .get(c.seq)
                    .is_none_or(|x| &x.tag != SEQ || !x.payload.is_empty())
                {
                    return err("sedl: chunk list 'seq ' index is not an empty 'seq ' chunk");
                }
                let mut seq = c.chunks[c.seq].clone();
                seq.payload = self.table_bytes(0)?;
                let list = c
                    .chunks
                    .iter()
                    .enumerate()
                    .map(|(k, x)| if k == c.seq { &seq } else { x });
                write_chunks(&mut out, list.chain(core::iter::once(&c.end)), "sedl")?;
            }
        }
        let n = out.len() as u32;
        out[8..12].copy_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&self.tail);
        Ok(out)
    }

    pub fn name(&self) -> String {
        name_of(&self.header)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(tag: &[u8; 4], payload: Vec<u8>, fill: u8) -> Chunk {
        let pad = vec![fill; align(16 + payload.len(), 4) - 16 - payload.len()];
        Chunk {
            tag: *tag,
            word: 0x0100_0000,
            align: 0xff04,
            payload,
            pad,
        }
    }

    fn header(count: u16) -> Vec<u8> {
        let mut h = vec![0xffu8; 0x30];
        h[0x10..0x16].copy_from_slice(b"A.SED\0");
        h[0x20..0x22].copy_from_slice(&count.to_le_bytes());
        h[0x25] = 0;
        h
    }

    fn smdl() -> Smdl {
        let mut song = vec![0xffu8; SONG];
        song[..4].copy_from_slice(b"song");
        song[16] = 1;
        song[17] = 0;
        Smdl {
            reserved: 0,
            id: 3,
            header: header(1),
            song,
            chunks: vec![
                chunk(b"trk ", vec![1, 2, 3, 4, 5], 0x98),
                chunk(b"trk ", vec![9; 8], 0),
            ],
            end: chunk(EOC, Vec::new(), 0),
        }
    }

    fn sedl() -> Sedl {
        let track = |n: u8| Track {
            header: vec![n; TRACK_HEADER],
            chunks: vec![chunk(b"trk ", vec![n; 3], 0x98)],
            end: chunk(EOC, Vec::new(), 0),
        };
        Sedl {
            reserved: 0,
            id: 9,
            header: header(3),
            slots: vec![true, false, true],
            gap: vec![0; 10],
            tracks: vec![track(1), track(2)],
            chunks: None,
            tail: b"swdl".to_vec(),
        }
    }

    fn sedl_chunks() -> Sedl {
        let mut s = sedl();
        s.header[0x25] = 1;
        s.gap = vec![0; 2];
        s.tail.clear();
        s.chunks = Some(SedlChunks {
            chunks: vec![chunk(SEQ, Vec::new(), 0), chunk(b"mcrl", vec![7; 5], 0x11)],
            seq: 0,
            end: chunk(EOD, Vec::new(), 0),
        });
        s
    }

    #[test]
    fn round_trips() {
        let d = smdl().to_bytes().unwrap();
        let s = Smdl::parse(&d).unwrap();
        assert_eq!(s, smdl());
        assert_eq!(s.to_bytes().unwrap(), d);
        assert_eq!(s.song_number(), 1);
        let d = sedl().to_bytes().unwrap();
        let s = Sedl::parse(&d).unwrap();
        assert_eq!(s, sedl());
        assert_eq!(s.to_bytes().unwrap(), d);
        assert_eq!(s.name(), "A.SED");
        let d = sedl_chunks().to_bytes().unwrap();
        assert_eq!(&d[0x40..0x44], SEQ);
        let s = Sedl::parse(&d).unwrap();
        assert_eq!(s, sedl_chunks());
        assert_eq!(s.to_bytes().unwrap(), d);
    }

    #[test]
    fn rejects_malformed() {
        let d = smdl().to_bytes().unwrap();
        assert!(Smdl::parse(&d[..d.len() - 1]).is_err());
        let mut v = d.clone();
        v[0xC] = 0x16;
        assert!(Smdl::parse(&v).is_err());
        let d = sedl().to_bytes().unwrap();
        let mut v = d.clone();
        v[0x40] = v[0x40].wrapping_add(4);
        assert!(Sedl::parse(&v).is_err());
        assert!(Sedl::parse(&d[..0x50]).is_err());
    }
}
