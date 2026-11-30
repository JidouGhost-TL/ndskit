//! `PIFF` (`.rbh`, `.bxml`): one engine's relocatable resource container.
//!
//! Typed from the retail reader: it checks `PIFF` and the form type `RBHF`, reads the
//! `RBHH` section table, then fills one section per data chunk (`BODY` raw; `PACK`,
//! `PKDB`, `PKDW`, `PKDL` compressed in blocks, the last three followed by a byte, u16
//! or u32 running-sum filter restarted per block), applies `RELC` relocations (a stored
//! u32 in the source section is an offset into the destination section) and registers
//! the `GLOB` symbols, which are found by a 16-bit name hash (`h = h + h*seed + byte`,
//! starting at the seed).
//!
//! ```text
//! 'PIFF' u32 size (= len - 8) 'RBHF', chunks {4cc, u32 n, n bytes} to the end
//! RBHH: 12-byte sections {u32 address (0 allocate, <0x1000 slot, else fixed),
//!       u32 size, u8 heap, u8 0, u16 align}
//! PACK*: blocks {u16 out_len, u16 comp_len, comp bytes}, u16 0, 0-3 zero bytes
//! RELC: u32 source section, u32 destination section, u32 offsets
//! GLOB: u32 count, u32 seed, count x {u16 name hash, u16 section, u32 offset}
//! ```
//!
//! The block codec: LSB-first bits; `gamma` = 1, then while a 1 bit, `v = v << 1 | bit`;
//! a literal run of `gamma` bytes (8 bits each, unaligned) is always followed by a match;
//! otherwise a flag bit chooses. A match copies `gamma + 2` bytes from an absolute
//! position in the block's output, coded in as many bits as the current length needs
//! (whole bytes while more than 7 bits remain). The stored chunks are kept, so the write
//! is exact; the encoder's choices are not reproducible.
//!
//! Images the program draws from a loaded file: the `TexturePool` (GX textures with
//! their palettes, named through `StringPool`) and sprite frames (`FRAMEPOOL` pieces over
//! `SPRBMPOOL` 1D characters with `PALETTEPOOL`/`PALETTE256POOL` palettes).
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;
use formatkit_layout::{iter_chunk_stream, ChunkSizeMode, ChunkStreamSpec, IntFieldSpec};

use crate::error::{field, Error, Result};
use crate::rd::{u32_at, Rd};
use crate::texel::{bgr555, canvas, char_pixel, decode_gx, gx_bits, put, words};

pub const MAGIC: &[u8; 4] = b"PIFF";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Section {
    pub address: u32,
    pub size: u32,
    pub heap: u8,
    pub reserved: u8,
    pub align: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub hash: u16,
    pub section: u16,
    pub offset: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chunk {
    Sections(Vec<Section>),
    Body(Vec<u8>),
    /// `PACK` (0), `PKDB` (1), `PKDW` (2), `PKDL` (4): the filter unit, the blocks as
    /// stored and the zero padding.
    Packed {
        unit: u8,
        blocks: Vec<(u16, Vec<u8>)>,
        pad: Vec<u8>,
    },
    Relocations {
        source: u32,
        dest: u32,
        offsets: Vec<u32>,
    },
    Globals {
        seed: u32,
        symbols: Vec<Symbol>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piff {
    pub chunks: Vec<Chunk>,
}

fn unit_of(k: &[u8]) -> Option<u8> {
    Some(match k {
        b"PACK" => 0,
        b"PKDB" => 1,
        b"PKDW" => 2,
        b"PKDL" => 4,
        _ => return None,
    })
}

impl Piff {
    pub fn parse(d: &[u8]) -> Result<Self> {
        let mut r = Rd::new(d, "PIFF");
        if &r.tag()? != MAGIC {
            return Err(Error::BadMagic);
        }
        let size = r.u32()? as usize;
        if size + 8 != d.len() {
            return Err(field("PIFF size", size as u32));
        }
        if &r.tag()? != b"RBHF" {
            return Err(field("form type", 0u32));
        }
        const PIFF_CHUNKS_SPEC: ChunkStreamSpec = ChunkStreamSpec {
            start_offset: 12,
            header_size: 8,
            tag_offset: 0,
            tag_len: 4,
            size_field: IntFieldSpec::u32_le(4),
            size_unit: 1,
            size_mode: ChunkSizeMode::PayloadOnly,
            alignment: 1,
            alignment_base: formatkit_layout::ChunkAlignmentBase::CarrierStart,
            trailer_size: 0,
            terminator_tag: None,
            emit_terminator: false,
            allowed_tags: None,
            stop_on_unknown_tag: false,
            terminate_on_zero_size: false,
            require_eof_closure: true,
            allow_truncated_final_chunk: false,
            max_chunks: 65_536,
        };
        let mut chunks = Vec::new();
        for chunk in iter_chunk_stream(d, &PIFF_CHUNKS_SPEC)
            .map_err(|e| Error::Decode(format!("PIFF: {e}")))?
        {
            let chunk = chunk.map_err(|e| Error::Decode(format!("PIFF: {e}")))?;
            let k: [u8; 4] = chunk.tag.try_into().unwrap();
            let p = chunk
                .payload(d)
                .ok_or_else(|| Error::Decode("PIFF: chunk payload out of bounds".into()))?;
            chunks.push(Self::chunk(&k, p, chunks.is_empty())?);
        }
        let f = Self { chunks };
        let data = f
            .chunks
            .iter()
            .filter(|c| matches!(c, Chunk::Body(_) | Chunk::Packed { .. }))
            .count();
        if data != f.sections().len() {
            return Err(field("data chunks", data as u32));
        }
        if f.chunks
            .iter()
            .filter(|c| matches!(c, Chunk::Globals { .. }))
            .count()
            > 1
        {
            return Err(field("GLOB chunks", 2u32));
        }
        Ok(f)
    }

    fn chunk(k: &[u8; 4], p: &[u8], first: bool) -> Result<Chunk> {
        if first != (k == b"RBHH") {
            return Err(field("RBHH position", u32::from_le_bytes(*k)));
        }
        let mut r = Rd::new(p, "PIFF chunk");
        Ok(match k {
            b"RBHH" => {
                if !p.len().is_multiple_of(12) {
                    return Err(field("RBHH size", p.len() as u32));
                }
                Chunk::Sections(
                    (0..p.len() / 12)
                        .map(|_| {
                            Ok(Section {
                                address: r.u32()?,
                                size: r.u32()?,
                                heap: r.u8()?,
                                reserved: r.u8()?,
                                align: r.u16()?,
                            })
                        })
                        .collect::<Result<_>>()?,
                )
            }
            b"BODY" => Chunk::Body(p.to_vec()),
            b"RELC" => {
                if p.len() < 8 || !p.len().is_multiple_of(4) {
                    return Err(field("RELC size", p.len() as u32));
                }
                let source = r.u32()?;
                let dest = r.u32()?;
                let offsets = (0..(p.len() - 8) / 4)
                    .map(|_| r.u32())
                    .collect::<Result<_>>()?;
                Chunk::Relocations {
                    source,
                    dest,
                    offsets,
                }
            }
            b"GLOB" => {
                let n = r.u32()? as usize;
                let seed = r.u32()?;
                if p.len() != 8 + 8 * n {
                    return Err(field("GLOB size", p.len() as u32));
                }
                let symbols = (0..n)
                    .map(|_| {
                        Ok(Symbol {
                            hash: r.u16()?,
                            section: r.u16()?,
                            offset: r.u32()?,
                        })
                    })
                    .collect::<Result<_>>()?;
                Chunk::Globals { seed, symbols }
            }
            _ => {
                let unit = unit_of(k).ok_or(field("chunk kind", u32::from_le_bytes(*k)))?;
                let mut blocks = Vec::new();
                loop {
                    let n = r.u16()?;
                    if n == 0 {
                        break;
                    }
                    let c = r.u16()? as usize;
                    blocks.push((n, r.take(c)?.to_vec()));
                }
                let pad = r.rest().to_vec();
                if pad.len() > 3
                    || pad.iter().any(|&b| b != 0)
                    || (!pad.is_empty() && !p.len().is_multiple_of(4))
                {
                    return Err(field("packed chunk padding", pad.len() as u32));
                }
                Chunk::Packed { unit, blocks, pad }
            }
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut body = b"RBHF".to_vec();
        for c in &self.chunks {
            let mut p = Vec::new();
            let kind: &[u8; 4] = match c {
                Chunk::Sections(s) => {
                    for x in s {
                        p.extend_from_slice(&x.address.to_le_bytes());
                        p.extend_from_slice(&x.size.to_le_bytes());
                        p.extend_from_slice(&[x.heap, x.reserved]);
                        p.extend_from_slice(&x.align.to_le_bytes());
                    }
                    b"RBHH"
                }
                Chunk::Body(b) => {
                    p.extend_from_slice(b);
                    b"BODY"
                }
                Chunk::Packed { unit, blocks, pad } => {
                    for (n, c) in blocks {
                        p.extend_from_slice(&n.to_le_bytes());
                        p.extend_from_slice(&(c.len() as u16).to_le_bytes());
                        p.extend_from_slice(c);
                    }
                    p.extend_from_slice(&[0, 0]);
                    p.extend_from_slice(pad);
                    match unit {
                        0 => b"PACK",
                        1 => b"PKDB",
                        2 => b"PKDW",
                        _ => b"PKDL",
                    }
                }
                Chunk::Relocations {
                    source,
                    dest,
                    offsets,
                } => {
                    for v in [*source, *dest].iter().chain(offsets) {
                        p.extend_from_slice(&v.to_le_bytes());
                    }
                    b"RELC"
                }
                Chunk::Globals { seed, symbols } => {
                    p.extend_from_slice(&(symbols.len() as u32).to_le_bytes());
                    p.extend_from_slice(&seed.to_le_bytes());
                    for s in symbols {
                        p.extend_from_slice(&s.hash.to_le_bytes());
                        p.extend_from_slice(&s.section.to_le_bytes());
                        p.extend_from_slice(&s.offset.to_le_bytes());
                    }
                    b"GLOB"
                }
            };
            body.extend_from_slice(kind);
            body.extend_from_slice(&(p.len() as u32).to_le_bytes());
            body.extend_from_slice(&p);
        }
        let mut o = MAGIC.to_vec();
        o.extend_from_slice(&(body.len() as u32).to_le_bytes());
        o.extend_from_slice(&body);
        o
    }

    pub fn sections(&self) -> &[Section] {
        match self.chunks.first() {
            Some(Chunk::Sections(s)) => s,
            _ => &[],
        }
    }

    /// Load: every section's bytes (decompressed and filtered), each the size the
    /// section table gives (zero-extended when its chunk is shorter).
    pub fn load(&self) -> Result<Loaded> {
        let secs = self.sections();
        let mut data = Vec::with_capacity(secs.len());
        let mut rel = HashMap::new();
        let mut glob = None;
        for c in &self.chunks {
            match c {
                Chunk::Body(b) => data.push(b.clone()),
                Chunk::Packed { unit, blocks, .. } => {
                    let mut out = Vec::new();
                    for (n, comp) in blocks {
                        let mut b = unpack_block(comp, *n as usize)?;
                        undelta(&mut b, *unit as usize);
                        out.extend_from_slice(&b);
                    }
                    data.push(out);
                }
                Chunk::Relocations {
                    source,
                    dest,
                    offsets,
                } => {
                    for &o in offsets {
                        rel.insert((*source, o), *dest);
                    }
                }
                Chunk::Globals { seed, symbols } => glob = Some((*seed, symbols.clone())),
                Chunk::Sections(_) => {}
            }
        }
        // The reader allocates (or takes from a slot) `size` bytes per section and reads
        // each data chunk's own length into it, so a chunk may be shorter than its
        // section; the rest is not written by the file and reads as zero here.
        for (k, (d, s)) in data.iter_mut().zip(secs).enumerate() {
            if d.len() > s.size as usize {
                return Err(field("section size", k as u32));
            }
            d.resize(s.size as usize, 0);
        }
        let (seed, symbols) = glob.unwrap_or_default();
        Ok(Loaded {
            sections: data,
            rel,
            seed,
            symbols,
        })
    }
}

/// One compressed block (see the module docs). Must use exactly the stored bytes.
pub fn unpack_block(comp: &[u8], n: usize) -> Result<Vec<u8>> {
    struct Bits<'a> {
        d: &'a [u8],
        p: usize,
        cur: u8,
        bi: u32,
    }
    impl Bits<'_> {
        fn byte(&mut self) -> Result<u8> {
            let b = *self
                .d
                .get(self.p)
                .ok_or(Error::Decode("PACK block overrun".into()))?;
            self.p += 1;
            Ok(b)
        }
        fn bit(&mut self) -> Result<u32> {
            if self.bi == 0 {
                self.cur = self.byte()?;
            }
            let b = (self.cur >> self.bi) as u32 & 1;
            self.bi = (self.bi + 1) & 7;
            Ok(b)
        }
        fn byte8(&mut self) -> Result<u8> {
            if self.bi == 0 {
                return self.byte();
            }
            let old = self.cur;
            self.cur = self.byte()?;
            Ok(self.cur << (8 - self.bi) | old >> self.bi)
        }
        fn gamma(&mut self) -> Result<usize> {
            let mut v = 1usize;
            while self.bit()? == 1 {
                v = v << 1 | self.bit()? as usize;
                if v > 1 << 24 {
                    return Err(Error::Decode("PACK gamma code too long".into()));
                }
            }
            Ok(v)
        }
        fn offset(&mut self, n: usize) -> Result<usize> {
            let (mut p, mut v, mut sh) = (n.saturating_sub(1), 0usize, 0);
            while p > 0x7F {
                v |= (self.byte8()? as usize) << sh;
                sh += 8;
                p >>= 8;
            }
            while p > 0 {
                v |= (self.bit()? as usize) << sh;
                sh += 1;
                p >>= 1;
            }
            Ok(v)
        }
    }
    let mut b = Bits {
        d: comp,
        p: 0,
        cur: 0,
        bi: 0,
    };
    let mut out = Vec::with_capacity(n);
    let mut state = 0;
    while out.len() < n {
        if state == 0 {
            state = b.bit()?;
        }
        if state == 0 {
            for _ in 0..b.gamma()? {
                let v = b.byte8()?;
                out.push(v);
            }
            state = 1;
        } else {
            let k = b.gamma()? + 2;
            let src = b.offset(out.len())?;
            if src >= out.len() {
                return Err(Error::Decode("PACK match source past output".into()));
            }
            for i in 0..k {
                out.push(out[src + i]);
            }
            state = 0;
        }
    }
    if out.len() != n || b.p != comp.len() {
        return Err(Error::Decode(format!(
            "PACK block: {} bytes from {} of {} stored",
            out.len(),
            b.p,
            comp.len()
        )));
    }
    Ok(out)
}

fn undelta(b: &mut [u8], unit: usize) {
    match unit {
        1 => {
            for i in 1..b.len() {
                b[i] = b[i].wrapping_add(b[i - 1]);
            }
        }
        2 => {
            for i in 1..b.len() / 2 {
                let v = u16::from_le_bytes([b[2 * i], b[2 * i + 1]])
                    .wrapping_add(u16::from_le_bytes([b[2 * i - 2], b[2 * i - 1]]));
                b[2 * i..2 * i + 2].copy_from_slice(&v.to_le_bytes());
            }
        }
        4 => {
            for i in 1..b.len() / 4 {
                let v = u32_at(b, 4 * i)
                    .unwrap()
                    .wrapping_add(u32_at(b, 4 * i - 4).unwrap());
                b[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        _ => {}
    }
}

/// The 16-bit symbol hash.
pub fn hash_name(name: &[u8], seed: u32) -> u16 {
    let mut v = seed & 0xFFFF;
    for &c in name {
        v = (v + v * seed + c as u32) & 0xFFFF;
    }
    v as u16
}

/// A loaded file: section bytes, relocations, symbols.
pub struct Loaded {
    pub sections: Vec<Vec<u8>>,
    /// `(source section, offset)` to destination section.
    pub rel: HashMap<(u32, u32), u32>,
    pub seed: u32,
    pub symbols: Vec<Symbol>,
}

/// One texture of the `TexturePool`.
pub struct Texture {
    pub name: Option<String>,
    pub format: u8,
    pub width: usize,
    pub height: usize,
    pub flags: u8,
    pub texels: Vec<u8>,
    pub palette: Vec<u16>,
}

impl Texture {
    /// Flag 0x40 makes color 0 transparent.
    pub fn to_image(&self) -> Result<Image> {
        decode_gx(
            self.format,
            self.width,
            self.height,
            self.width,
            &self.texels,
            &self.palette,
            self.flags & 0x40 != 0,
        )
    }
}

impl Loaded {
    pub fn symbol(&self, name: &[u8]) -> Option<(usize, usize)> {
        let h = hash_name(name, self.seed);
        self.symbols
            .iter()
            .find(|s| s.hash == h)
            .map(|s| (s.section as usize, s.offset as usize))
    }

    /// The relocated pointer stored at `(sec, off)`: destination section and offset.
    pub fn ptr(&self, sec: usize, off: usize) -> Option<(usize, usize)> {
        let d = *self.rel.get(&(sec as u32, off as u32))?;
        let v = u32_at(self.sections.get(sec)?, off)?;
        Some((d as usize, v as usize))
    }

    fn bytes(&self, (sec, off): (usize, usize), n: usize) -> Option<&[u8]> {
        self.sections.get(sec)?.get(off..off.checked_add(n)?)
    }

    fn cstr(&self, (sec, off): (usize, usize)) -> Option<String> {
        let s = self.sections.get(sec)?.get(off..)?;
        let n = s.iter().position(|&b| b == 0)?;
        Some(String::from_utf8_lossy(&s[..n]).into_owned())
    }

    /// The `TexturePool`: `u32 count`, entries `{u16, u16 name index, texture*, palette*}`;
    /// texture `{u8 format, u8 log2 w, u8 log2 h, u8 flags, data*, u16 size (32- or 16-byte
    /// units, by engine version), u16}`,
    /// palette `{u8, u8, u16, colors*, u16 size/32, u16 bytes}`.
    pub fn textures(&self) -> Result<Vec<Texture>> {
        let Some((sec, off)) = self.symbol(b"TexturePool") else {
            return Ok(Vec::new());
        };
        let names = self.symbol(b"StringPool");
        let bad = || field("TexturePool", off as u32);
        let n = u32_at(self.sections.get(sec).ok_or_else(bad)?, off).ok_or_else(bad)? as usize;
        let mut out = Vec::new();
        for i in 0..n {
            let e = off + 4 + 12 * i;
            let d = self.bytes((sec, e), 12).ok_or_else(bad)?;
            let ni = u16::from_le_bytes([d[2], d[3]]) as usize;
            let name = names
                .and_then(|(s, o)| self.ptr(s, o + 4 * ni))
                .and_then(|p| self.cstr(p));
            let Some(t) = self.ptr(sec, e + 4) else {
                continue;
            };
            let td = self.bytes(t, 12).ok_or_else(bad)?;
            let (format, ls, lt, flags) = (td[0], td[1], td[2], td[3]);
            let Some(bits) = gx_bits(format).filter(|_| ls <= 10 && lt <= 10) else {
                return Err(field("texture format", format));
            };
            // The texture binder writes bytes 0..3 straight into the GX texture image
            // parameter (format, log2 width - 3, log2 height - 3), so the hardware reads
            // `w * h * bits / 8` texel bytes. The u16 at +8 is the size in 32-byte units
            // in some versions of the engine and in 16-byte units in others, so it is
            // not used here.
            let size = (1usize << ls) * (1usize << lt) * bits / 8;
            let texels = self
                .ptr(t.0, t.1 + 4)
                .and_then(|p| self.bytes(p, size))
                .ok_or_else(bad)?
                .to_vec();
            let palette = match self.ptr(sec, e + 8) {
                Some(p) => {
                    let pd = self.bytes(p, 12).ok_or_else(bad)?;
                    // The last field is the palette's byte count (the size in 32-byte
                    // units rounds it up).
                    let psize = u16::from_le_bytes([pd[10], pd[11]]) as usize;
                    words(
                        self.ptr(p.0, p.1 + 4)
                            .and_then(|q| self.bytes(q, psize))
                            .ok_or_else(bad)?,
                    )
                }
                None => Vec::new(),
            };
            out.push(Texture {
                name,
                format,
                width: 1 << ls,
                height: 1 << lt,
                flags,
                texels,
                palette,
            });
        }
        Ok(out)
    }

    /// Sprite frames: `FRAMEPOOL` is a u32 offset table, each frame `{u8 pieces, u8,
    /// s16 palette (<0: 256-color palette -1-p), u16 w, u16 h, s16 x, s16 y}` and 12-byte
    /// pieces `{s16 character (32-byte units into SPRBMPOOL), u16 flags (h-flip 0, v-flip
    /// 1, log2(w/8) 8-9, log2(h/8) 10-11), u16[2], s16 x, s16 y}`. `None` without sprites;
    /// an empty frame draws as `None`.
    pub fn sprite_frames(&self) -> Option<Result<Vec<Option<Image>>>> {
        let fp = self.symbol(b"FRAMEPOOL")?;
        let bm = self.symbol(b"SPRBMPOOL")?;
        Some(self.frames(fp, bm))
    }

    fn frames(&self, fp: (usize, usize), bm: (usize, usize)) -> Result<Vec<Option<Image>>> {
        let bad = || field("FRAMEPOOL", fp.1 as u32);
        let d = self.sections.get(fp.0).ok_or_else(bad)?;
        let first = u32_at(d, fp.1).ok_or_else(bad)? as usize;
        if first == 0 || !first.is_multiple_of(4) {
            return Err(bad());
        }
        let bitmaps = self
            .sections
            .get(bm.0)
            .and_then(|s| s.get(bm.1..))
            .ok_or_else(bad)?;
        let pal16 = self
            .symbol(b"PALETTEPOOL")
            .and_then(|p| self.sections.get(p.0)?.get(p.1..));
        let pal256 = self
            .symbol(b"PALETTE256POOL")
            .and_then(|p| self.sections.get(p.0)?.get(p.1..));
        let mut out = Vec::new();
        for i in 0..first / 4 {
            let fo = fp.1 + u32_at(d, fp.1 + 4 * i).ok_or_else(bad)? as usize;
            let h = d.get(fo..fo + 12).ok_or_else(bad)?;
            let count = h[0] as usize;
            let pal = i16::from_le_bytes([h[2], h[3]]);
            if count == 0 {
                out.push(None);
                continue;
            }
            let (bpp, colors) = if pal < 0 {
                let o = (-1 - pal as i32) as usize * 512;
                (
                    8,
                    pal256
                        .and_then(|p| p.get(o..o + 512))
                        .map(words)
                        .unwrap_or_default(),
                )
            } else {
                let o = pal as usize * 32;
                (
                    4,
                    pal16
                        .and_then(|p| p.get(o..o + 32))
                        .map(words)
                        .unwrap_or_default(),
                )
            };
            let mut pieces = Vec::new();
            for k in 0..count {
                let p = d.get(fo + 12 + 12 * k..fo + 24 + 12 * k).ok_or_else(bad)?;
                let r = |o: usize| u16::from_le_bytes([p[o], p[o + 1]]);
                let fl = r(2);
                pieces.push((
                    r(0) as i16 as isize,
                    fl,
                    r(8) as i16 as isize,
                    r(10) as i16 as isize,
                    8usize << (fl >> 8 & 3),
                    8usize << (fl >> 10 & 3),
                ));
            }
            let x0 = pieces.iter().map(|p| p.2).min().unwrap();
            let y0 = pieces.iter().map(|p| p.3).min().unwrap();
            let x1 = pieces.iter().map(|p| p.2 + p.4 as isize).max().unwrap();
            let y1 = pieces.iter().map(|p| p.3 + p.5 as isize).max().unwrap();
            let mut img = canvas((x1 - x0) as usize, (y1 - y0) as usize);
            for &(ch, fl, x, y, pw, ph) in pieces.iter().rev() {
                if ch < 0 {
                    return Err(field("sprite character", 0u32));
                }
                let src = bitmaps.get(ch as usize * 32..).unwrap_or(&[]);
                for sy in 0..ph {
                    for sx in 0..pw {
                        let t = (sy / 8) * (pw / 8) + sx / 8;
                        let v = char_pixel(src, t, sx % 8, sy % 8, bpp)
                            .ok_or(Error::Decode("sprite character past SPRBMPOOL".into()))?;
                        if v == 0 {
                            continue;
                        }
                        let px = colors
                            .get(v as usize)
                            .map_or([255, 0, 255, 255], |&c| bgr555(c, 255));
                        let dx = if fl & 1 != 0 { pw - 1 - sx } else { sx };
                        let dy = if fl & 2 != 0 { ph - 1 - sy } else { sy };
                        put(&mut img, (x - x0) as usize + dx, (y - y0) as usize + dy, px);
                    }
                }
            }
            out.push(Some(img));
        }
        Ok(out)
    }
}
