//! Ogg streams (`OggS`; `.ogg`, `.ogr` Vorbis and `.spx` Speex).
//!
//! **Published specifications:** the Ogg page layout and its CRC from RFC 3533; the Vorbis
//! identification and comment headers from the Vorbis I specification (Xiph.Org, §4.2 and
//! §5); the Speex header from the Speex codec manual ("Speex header" / Ogg mapping).
//! Granule positions are PCM sample counts for both codecs, so a stream lasts
//! `last granule / rate`. Vorbis audio is decoded with the `lewton` crate. Speex is not
//! decoded (no Rust implementation of the codec is used here).
//!
//! The model keeps every page verbatim (header fields, lacing values, body) plus any bytes
//! after the last page, so the write is exact; every page CRC is verified on parse.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::bytes::*;
use crate::MediaError;
use serde_json::{json, Value};

/// CRC-32 of RFC 3533: polynomial 0x04C11DB7, initial value 0, no reflection, no final
/// XOR, computed with the CRC field zeroed.
pub fn ogg_crc(data: &[u8]) -> u32 {
    data.iter()
        .fold(0u32, |c, &b| (c << 8) ^ OGG_CRC_TABLE[((c >> 24) as u8 ^ b) as usize])
}

const OGG_CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut r = (i as u32) << 24;
        let mut k = 0;
        while k < 8 {
            r = if r & 0x8000_0000 != 0 {
                (r << 1) ^ 0x04C1_1DB7
            } else {
                r << 1
            };
            k += 1;
        }
        t[i] = r;
        i += 1;
    }
    t
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub version: u8,
    pub header_type: u8,
    pub granule: u64,
    pub serial: u32,
    pub sequence: u32,
    pub crc: u32,
    pub lacing: Vec<u8>,
    pub body: Vec<u8>,
}

impl Page {
    pub fn is_bos(&self) -> bool {
        self.header_type & 2 != 0
    }
    pub fn is_eos(&self) -> bool {
        self.header_type & 4 != 0
    }
    pub fn is_continued(&self) -> bool {
        self.header_type & 1 != 0
    }

    fn write(&self, v: &mut Vec<u8>) {
        v.extend_from_slice(b"OggS");
        v.push(self.version);
        v.push(self.header_type);
        v.extend_from_slice(&self.granule.to_le_bytes());
        put32(v, self.serial);
        put32(v, self.sequence);
        put32(v, self.crc);
        v.push(self.lacing.len() as u8);
        v.extend_from_slice(&self.lacing);
        v.extend_from_slice(&self.body);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Codec {
    Vorbis {
        channels: u8,
        rate: u32,
        bitrate_max: i32,
        bitrate_nominal: i32,
        bitrate_min: i32,
        blocksizes: (u16, u16),
    },
    Speex {
        version: String,
        rate: u32,
        mode: i32,
        channels: u32,
        bitrate: i32,
        frame_size: u32,
        vbr: bool,
        frames_per_packet: u32,
    },
    Other(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreamInfo {
    pub serial: u32,
    pub codec: Codec,
    pub vendor: Option<String>,
    pub comments: Vec<String>,
    pub pages: usize,
    pub packets: usize,
    pub last_granule: Option<u64>,
    pub eos: bool,
}

impl StreamInfo {
    pub fn rate(&self) -> u32 {
        match &self.codec {
            Codec::Vorbis { rate, .. } | Codec::Speex { rate, .. } => *rate,
            Codec::Other(_) => 0,
        }
    }
    pub fn channels(&self) -> u32 {
        match &self.codec {
            Codec::Vorbis { channels, .. } => u32::from(*channels),
            Codec::Speex { channels, .. } => *channels,
            Codec::Other(_) => 0,
        }
    }
    pub fn comment(&self, key: &str) -> Option<&str> {
        self.comments.iter().find_map(|c| {
            let (k, v) = c.split_once('=')?;
            k.eq_ignore_ascii_case(key).then_some(v)
        })
    }
    pub fn duration_secs(&self) -> Option<f64> {
        let r = self.rate();
        (r != 0).then_some(())?;
        self.last_granule.map(|g| g as f64 / r as f64)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ogg {
    pub pages: Vec<Page>,
    pub trailing: Vec<u8>,
}

fn parse_comments(p: &[u8], skip: usize) -> Option<(String, Vec<String>)> {
    let mut o = skip;
    if p.len() < o + 4 {
        return None;
    }
    let vl = le32(p, o) as usize;
    o += 4;
    let vendor = String::from_utf8_lossy(p.get(o..o + vl)?).into_owned();
    o += vl;
    let n = le32(p.get(o..o + 4)?, 0) as usize;
    o += 4;
    let mut out = Vec::new();
    for _ in 0..n.min(10_000) {
        let l = le32(p.get(o..o + 4)?, 0) as usize;
        o += 4;
        out.push(String::from_utf8_lossy(p.get(o..o + l)?).into_owned());
        o += l;
    }
    Some((vendor, out))
}

impl Ogg {
    pub fn probe(d: &[u8]) -> bool {
        d.len() >= 27 && &d[..4] == b"OggS"
    }

    pub fn parse(d: &[u8]) -> Result<Self, MediaError> {
        if !Self::probe(d) {
            return Err(MediaError::BadMagic);
        }
        let mut pages = Vec::new();
        let mut o = 0;
        while o + 27 <= d.len() && &d[o..o + 4] == b"OggS" {
            let nseg = d[o + 26] as usize;
            need(d, o + 27, nseg, "Ogg lacing")?;
            let lacing = d[o + 27..o + 27 + nseg].to_vec();
            let blen: usize = lacing.iter().map(|&x| x as usize).sum();
            let hlen = 27 + nseg;
            need(d, o + hlen, blen, "Ogg page body")?;
            let page = Page {
                version: d[o + 4],
                header_type: d[o + 5],
                granule: le64(d, o + 6),
                serial: le32(d, o + 14),
                sequence: le32(d, o + 18),
                crc: le32(d, o + 22),
                lacing,
                body: d[o + hlen..o + hlen + blen].to_vec(),
            };
            if page.version != 0 || page.header_type & !7 != 0 {
                return Err(bad(format!(
                    "Ogg: page {} version {} type {:#x}",
                    pages.len(),
                    page.version,
                    page.header_type
                )));
            }
            let mut raw = d[o..o + hlen + blen].to_vec();
            raw[22..26].fill(0);
            if ogg_crc(&raw) != page.crc {
                return Err(bad(format!("Ogg: page {} CRC mismatch", pages.len())));
            }
            pages.push(page);
            o += hlen + blen;
        }
        let ogg = Ogg {
            pages,
            trailing: d[o..].to_vec(),
        };
        ogg.check_sequences()?;
        Ok(ogg)
    }

    fn check_sequences(&self) -> Result<(), MediaError> {
        let mut next: HashMap<u32, u32> = Default::default();
        for (i, p) in self.pages.iter().enumerate() {
            match next.get(&p.serial) {
                None if !p.is_bos() => {
                    return Err(bad(format!(
                        "Ogg: page {i} starts stream {:#x} without BOS",
                        p.serial
                    )))
                }
                Some(_) if p.is_bos() => {
                    return Err(bad(format!("Ogg: second BOS for stream {:#x}", p.serial)))
                }
                Some(&s) if s != p.sequence => {
                    return Err(bad(format!(
                        "Ogg: page {i} sequence {} (expected {s})",
                        p.sequence
                    )))
                }
                _ => {}
            }
            next.insert(p.serial, p.sequence.wrapping_add(1));
        }
        Ok(())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::new();
        for p in &self.pages {
            p.write(&mut v);
        }
        v.extend_from_slice(&self.trailing);
        v
    }

    /// Packets of one stream, reassembled from lacing values (a packet ends at a lacing
    /// value below 255).
    pub fn packets(&self, serial: u32, limit: usize) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let mut cur = Vec::new();
        for p in self.pages.iter().filter(|p| p.serial == serial) {
            let mut o = 0;
            for &l in &p.lacing {
                cur.extend_from_slice(&p.body[o..o + l as usize]);
                o += l as usize;
                if l < 255 {
                    out.push(core::mem::take(&mut cur));
                    if out.len() >= limit {
                        return out;
                    }
                }
            }
        }
        out
    }

    pub fn streams(&self) -> Vec<StreamInfo> {
        let mut serials: Vec<u32> = Vec::new();
        for p in &self.pages {
            if p.is_bos() && !serials.contains(&p.serial) {
                serials.push(p.serial);
            }
        }
        serials
            .into_iter()
            .map(|s| {
                let pk = self.packets(s, 2);
                let first = pk.first().cloned().unwrap_or_default();
                let codec = if first.len() >= 30 && &first[..7] == b"\x01vorbis" {
                    Codec::Vorbis {
                        channels: first[11],
                        rate: le32(&first, 12),
                        bitrate_max: le32(&first, 16) as i32,
                        bitrate_nominal: le32(&first, 20) as i32,
                        bitrate_min: le32(&first, 24) as i32,
                        blocksizes: (1 << (first[28] & 15), 1 << (first[28] >> 4)),
                    }
                } else if first.len() >= 80 && &first[..8] == b"Speex   " {
                    let i = |k: usize| le32(&first, 28 + 4 * k);
                    Codec::Speex {
                        version: String::from_utf8_lossy(&first[8..28])
                            .trim_end_matches('\0')
                            .to_string(),
                        rate: i(2),
                        mode: i(3) as i32,
                        channels: i(5),
                        bitrate: i(6) as i32,
                        frame_size: i(7),
                        vbr: i(8) != 0,
                        frames_per_packet: i(9),
                    }
                } else {
                    Codec::Other(first.iter().take(8).copied().collect())
                };
                let (vendor, comments) = match (&codec, pk.get(1)) {
                    (Codec::Vorbis { .. }, Some(c)) if c.starts_with(b"\x03vorbis") => {
                        parse_comments(c, 7).unwrap_or_default()
                    }
                    (Codec::Speex { .. }, Some(c)) => parse_comments(c, 0).unwrap_or_default(),
                    _ => Default::default(),
                };
                let pages: Vec<&Page> = self.pages.iter().filter(|p| p.serial == s).collect();
                StreamInfo {
                    serial: s,
                    codec,
                    vendor: (!vendor.is_empty()).then_some(vendor),
                    comments,
                    pages: pages.len(),
                    packets: pages
                        .iter()
                        .map(|p| p.lacing.iter().filter(|&&l| l < 255).count())
                        .sum(),
                    last_granule: pages
                        .iter()
                        .rev()
                        .map(|p| p.granule)
                        .find(|&g| g != u64::MAX),
                    eos: pages.last().is_some_and(|p| p.is_eos()),
                }
            })
            .collect()
    }

    /// Decode a single-stream Vorbis file to interleaved 16-bit PCM (rate, channels,
    /// samples).
    ///
    /// Needs the `std` feature (`lewton` reads through `std::io`).
    #[cfg(feature = "std")]
    pub fn decode_vorbis(&self) -> Result<(u32, u16, Vec<i16>), MediaError> {
        let mut bytes = Vec::new();
        for p in &self.pages {
            p.write(&mut bytes);
        }
        let mut r = lewton::inside_ogg::OggStreamReader::new(std::io::Cursor::new(bytes))
            .map_err(|e| bad(format!("Vorbis: {e}")))?;
        let rate = r.ident_hdr.audio_sample_rate;
        let ch = u16::from(r.ident_hdr.audio_channels);
        let mut out = Vec::new();
        while let Some(pck) = r
            .read_dec_packet_itl()
            .map_err(|e| bad(format!("Vorbis: {e}")))?
        {
            out.extend_from_slice(&pck);
        }
        Ok((rate, ch, out))
    }

    pub fn info(&self) -> Value {
        let streams = self.streams();
        json!({
            "format": "Ogg",
            "pages": self.pages.len(),
            "streams": streams.iter().map(|s| {
                let codec = match &s.codec {
                    Codec::Vorbis { channels, rate, bitrate_nominal, bitrate_max, bitrate_min, blocksizes } => json!({
                        "codec": "Vorbis", "channels": channels, "rate": rate, "bitrate_nominal": bitrate_nominal,
                        "bitrate_max": bitrate_max, "bitrate_min": bitrate_min, "blocksizes": [blocksizes.0, blocksizes.1]}),
                    Codec::Speex { version, rate, mode, channels, bitrate, frame_size, vbr, frames_per_packet } => json!({
                        "codec": "Speex", "encoder": version, "channels": channels, "rate": rate, "mode": mode,
                        "bitrate": bitrate, "frame_size": frame_size, "vbr": vbr, "frames_per_packet": frames_per_packet}),
                    Codec::Other(m) => json!({"codec": "unknown", "magic": format!("{m:02x?}")}),
                };
                json!({
                    "serial": format!("{:#010x}", s.serial),
                    "codec": codec,
                    "vendor": s.vendor,
                    "comments": s.comments,
                    "pages": s.pages,
                    "packets": s.packets,
                    "samples": s.last_granule,
                    "duration_s": s.duration_secs(),
                    "eos": s.eos,
                    "loop": s.comment("LOOPSTART").map(|st| json!({
                        "start": st, "length": s.comment("LOOPLENGTH"), "end": s.comment("LOOPEND")})),
                })
            }).collect::<Vec<_>>(),
            "trailing_bytes": self.trailing.len(),
        })
    }
}
