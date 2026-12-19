//! Enumerate every object in a cartridge image: the filesystem files, then whatever they
//! contain. Tagged-compressed streams are expanded (strict `nds_compress::probe`), as
//! are whole-file zlib streams (checksum verified), both `LZ77`-prefixed shapes
//! (`nds_compress::wrapped`) and `.blz` files (backward codec); a 4-byte `nftr` prefix in
//! front of a font is stepped over. NARC and SDAT archives and `TBND` bundles are
//! recursed into, and a buffer holding several NITRO-System files back to back (each
//! `fileSize` ending where the next header starts) is split into its files (`CONCAT`).
//! Engine wrappers (`1OZL`, `ASBASEFILE00`, `PACK`, `LMPK`, `LMP2`, one-block `RLE!`) are
//! expanded like
//! compression, `PACK` objects split over `.f2`, `.f3`, … files are joined, and engine
//! archives (`ARCH`, `KAPH`, `XapA`, multi-block `RLE!`) are recursed into (`nds-engine-codec`,
//! `nds-engine-archive`).
//! Each object records the container chain that leads to it, so it can
//! be re-derived from the ROM bytes alone.

use std::sync::Arc;

use ndskit::compress::{self, backward, wrapped, Method, DEFAULT_MAX_OUTPUT};
use ndskit::fs::{FileKind, FileSystem};
use serde_json::{json, Value};

/// Deepest container nesting followed.
pub const MAX_DEPTH: usize = 6;

/// Where an object's bytes live.
#[derive(Clone)]
pub enum Src {
    /// `rom[start..start + len]`.
    Rom(usize, usize),
    /// `buf[start..start + len]` of a decoded buffer.
    Buf(Arc<Vec<u8>>, usize, usize),
}

impl Src {
    pub fn bytes<'a>(&'a self, rom: &'a [u8]) -> &'a [u8] {
        match self {
            Src::Rom(s, n) => &rom[*s..*s + *n],
            Src::Buf(b, s, n) => &b[*s..*s + *n],
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Src::Rom(_, n) | Src::Buf(_, _, n) => *n,
        }
    }

    /// The sub-range `off..off + len` of this source.
    fn slice(&self, off: usize, len: usize) -> Src {
        match self {
            Src::Rom(s, _) => Src::Rom(s + off, len),
            Src::Buf(b, s, _) => Src::Buf(b.clone(), s + off, len),
        }
    }

    pub fn rom_offset(&self) -> Option<usize> {
        match self {
            Src::Rom(s, _) => Some(*s),
            Src::Buf(..) => None,
        }
    }
}

/// One object: a filesystem file, an archive member, the banner, or the decoded content
/// of any of those.
pub struct Obj {
    /// Display path: the FNT path, then `#<id>[:<name>]` per NARC member and
    /// `#sdat:<SECTION>/<name>` per SDAT member.
    pub path: String,
    /// Relative export path stem (sanitized).
    pub key: String,
    /// Steps from the ROM file to this object's stored bytes.
    pub chain: Vec<Value>,
    /// Stored bytes (before `compression`).
    pub stored: Src,
    /// Compression undone to get `content`.
    pub compression: Option<&'static str>,
    pub content: Src,
    /// Pairing group: the ROM directory for filesystem files, the parent archive for
    /// members.
    pub group: String,
    /// Order within the group (file id or member id), for nearest-neighbour pairing.
    pub order: usize,
    /// Leaf name (may be empty for unnamed archive members).
    pub name: String,
    pub ext: String,
    /// Signature in reading order (`NCGR`, `BMD0`, ...), or `hex:xxxxxxxx`, `(empty)`.
    pub sig: String,
    /// Index of the containing archive object.
    pub parent: Option<usize>,
    /// Extra facts from the container (SDAT record names, bank wave archives).
    pub meta: Value,
    /// Problems found while walking (bad archive, failed decompression).
    pub walk_errors: Vec<String>,
}

/// Stored-order NITRO-System G2D signatures, by their reading-order names.
const REVERSED: [(&[u8; 4], &str); 11] = [
    (b"RLCN", "NCLR"),
    (b"RPCN", "NCPR"),
    (b"RGCN", "NCGR"),
    (b"RBCN", "NCBR"),
    (b"RCSN", "NSCR"),
    (b"RECN", "NCER"),
    (b"RNAN", "NANR"),
    (b"RCMN", "NMCR"),
    (b"RAMN", "NMAR"),
    (b"RNEN", "NENR"),
    (b"RTFN", "NFTR"),
];

/// Signature of `data` in reading order.
pub fn sniff(data: &[u8]) -> String {
    if data.is_empty() {
        return "(empty)".into();
    }
    if data.len() < 4 {
        return format!("hex:{}", hex(data));
    }
    let m: [u8; 4] = data[..4].try_into().unwrap();
    for (stored, name) in REVERSED {
        if &m == stored {
            return name.to_string();
        }
    }
    if data.starts_with(b"<?xml") || data.starts_with(b"\xef\xbb\xbf<?xml") {
        return "XML".into();
    }
    if m.iter().all(|c| (0x20..0x7F).contains(c)) {
        return String::from_utf8_lossy(&m).into_owned();
    }
    format!("hex:{}", hex(&m))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn ext_of(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    match base.rsplit_once('.') {
        Some((_, e)) => e.to_ascii_lowercase(),
        None => String::new(),
    }
}

/// One path component made safe for every filesystem.
pub fn safe_component(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() || out == "." || out == ".." {
        out = format!("_{out}");
    }
    if out.len() > 96 {
        out.truncate(96);
    }
    out
}

fn safe_path(p: &str) -> String {
    p.split('/')
        .filter(|c| !c.is_empty())
        .map(safe_component)
        .collect::<Vec<_>>()
        .join("/")
}

fn method_name(tag: u8) -> &'static str {
    match tag {
        0x10 => "lz10",
        0x11 => "lz11",
        0x24 => "huff4",
        0x28 => "huff8",
        0x30 => "rl",
        0x81 => "diff8",
        0x82 => "diff16",
        _ => "tagged",
    }
}

/// Cheap plausibility check of a tagged header before running the decoder (same bounds
/// as the census).
fn plausible_tagged(data: &[u8]) -> bool {
    if data.len() < 5 || Method::from_tag(data[0]).is_none() {
        return false;
    }
    let tag = data[0];
    let mut dest = u32::from_le_bytes([data[1], data[2], data[3], 0]) as usize;
    let mut hlen = 4;
    if dest == 0 && matches!(tag, 0x10 | 0x11) && data.len() >= 8 {
        dest = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
        hlen = 8;
    }
    let n = data.len() - hlen;
    if dest == 0 || dest > DEFAULT_MAX_OUTPUT || n == 0 {
        return false;
    }
    match tag {
        0x10 | 0x11 => {
            let ratio = if tag == 0x10 { 9 } else { 4096 };
            n <= dest * 9 / 8 + 64 && dest <= n * ratio + 64
        }
        0x24 | 0x28 => n >= 6 && dest <= n * 8 * if tag == 0x28 { 2 } else { 1 } + 64,
        0x30 => n <= dest * 129 / 128 + 64 && dest <= n * 65 + 64,
        _ => {
            let unit = if tag == 0x81 { 1 } else { 2 };
            dest <= n && n <= dest + 32 && dest.is_multiple_of(unit)
        }
    }
}

/// Undo the stored compression of `data`, if any.
pub(crate) fn decompress(data: &[u8], ext: &str) -> Option<(&'static str, Vec<u8>)> {
    if let Some(r) = engine_wrapper(data) {
        return Some(r);
    }
    if ext == "blz" {
        if let Some(out) = backward::probe(data, DEFAULT_MAX_OUTPUT) {
            return Some(("blz", out));
        }
    }
    if wrapped::detect(data).is_some() {
        if let Ok((shape, out)) = wrapped::decode(data, DEFAULT_MAX_OUTPUT) {
            return Some((shape.name(), out));
        }
    }
    // A zlib stream (RFC 1950): header check bits, then DEFLATE, then an Adler-32 of
    // the output that must match, which rules out chance matches.
    if data.len() > 6
        && data[0] & 0x0f == 8
        && data[0] >> 4 <= 7
        && (u16::from(data[0]) << 8 | u16::from(data[1])) % 31 == 0
    {
        if let Ok(out) = formatkit_codec::zlib_inflate_with_limit(data, DEFAULT_MAX_OUTPUT) {
            return Some(("zlib", out));
        }
    }
    // A final copy that runs past the declared size is not what an encoder writes: the
    // bytes are plain data that begins like a stream header.
    if plausible_tagged(data) && !compress::lz::last_copy_overruns(data) {
        if let Some(out) = compress::probe(data, DEFAULT_MAX_OUTPUT) {
            return Some((method_name(data[0]), out.bytes));
        }
    }
    None
}

/// Engine compression wrappers (`nds-engine-codec`), each recognised by its magic and
/// accepted only when the whole file is one stream of the declared size.
fn engine_wrapper(data: &[u8]) -> Option<(&'static str, Vec<u8>)> {
    use ndskit::engine_codec as ec;
    if ec::lzo1::is_lzo1(data) {
        return ec::lzo1::decode(data).ok().map(|out| ("1ozl", out));
    }
    if ec::asba::is_asba(data) {
        return ec::asba::decode(data).ok().map(|out| ("asba", out));
    }
    if ec::pack::is_pack(data) {
        // Only a whole object; split objects are joined after the walk.
        let f = ec::pack::PackFile::parse(data).ok()?;
        return (!f.more && f.part == f.total)
            .then(|| f.decode().ok())
            .flatten()
            .map(|out| ("pack", out));
    }
    if let Some(kind) = ec::lmp::Kind::sniff(data) {
        return ec::lmp::decode(data).ok().map(|out| (kind.name(), out));
    }
    if ec::rle::is_rle(data) {
        // One block; a file of several is a container of blocks.
        return ec::rle::decode_single(data).ok().map(|out| ("rle!", out));
    }
    None
}

/// A cartridge image inside a file (a download-play child, a nested `.srl`): a header
/// whose CRC checks, the logo CRC as well unless the name says `.srl` / `.nds`, and a
/// filesystem that parses. The rebuild's unpacker uses the same test, so both walk the
/// same children.
pub(crate) fn is_child_rom(data: &[u8], name: &str) -> bool {
    if data.len() < 0x8000 {
        return false;
    }
    let Ok(h) = ndskit::rom::Header::parse(data) else {
        return false;
    };
    let ext = ext_of(name);
    (h.header_crc16_ok && (h.logo_crc16_ok || ext == "srl" || ext == "nds"))
        && FileSystem::parse(data).is_ok()
}

/// Layer name of a 4-byte `nftr` prefix in front of an `RTFN` font.
pub const NFTR_PREFIX: &str = "nftr-prefix";

/// A font behind the 4-byte ASCII prefix `nftr` (corpus-derived: one engine stores its
/// fonts this way; the rest of the file is a complete NFTR).
pub(crate) fn is_nftr_prefixed(data: &[u8]) -> bool {
    data.len() > 8 && data.starts_with(b"nftr") && &data[4..8] == b"RTFN"
}

/// The members of a `TBND` bundle (corpus-derived, one title): `"TBND"`, a u32 member
/// count, then per member a 4-byte ASCII type tag (`NCGR`, `NCLR`, `.que`, ...) and a u32
/// offset.
/// Members follow the table in order and run to the next offset (the last to the end of
/// the file); each is a tagged-compressed stream in the corpus, padded with `0xFF` to a
/// multiple of 4 bytes (see [`ff_padding`]). Returns `(tag, start, len)`, or `None` unless
/// the table is exactly that.
pub(crate) fn tbnd_members(data: &[u8]) -> Option<Vec<([u8; 4], usize, usize)>> {
    let u32_at = |o: usize| -> Option<usize> {
        Some(u32::from_le_bytes(data.get(o..o + 4)?.try_into().ok()?) as usize)
    };
    if !data.starts_with(b"TBND") {
        return None;
    }
    let n = u32_at(4)?;
    if n == 0 || n > 4096 {
        return None;
    }
    let table_end = 8 + 8 * n;
    let mut ents = Vec::with_capacity(n);
    for k in 0..n {
        let tag: [u8; 4] = data.get(8 + 8 * k..12 + 8 * k)?.try_into().ok()?;
        if !tag.iter().all(|c| c.is_ascii_graphic()) {
            return None;
        }
        ents.push((tag, u32_at(12 + 8 * k)?));
    }
    if ents[0].1 != table_end {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        let start = ents[k].1;
        let end = ents.get(k + 1).map_or(data.len(), |e| e.1);
        if end <= start || end > data.len() {
            return None;
        }
        out.push((ents[k].0, start, end - start));
    }
    Some(out)
}

/// The `0xFF` alignment bytes after a tagged-compressed stream that starts at `start` of
/// its buffer: fewer than 4, all `0xFF`, ending on a 4-byte boundary. 0 when `member` is
/// not such a stream followed by such padding.
fn ff_padding(member: &[u8], start: usize) -> usize {
    if !plausible_tagged(member) {
        return 0;
    }
    let Ok(out) = compress::decode(member, DEFAULT_MAX_OUTPUT) else {
        return 0;
    };
    let tail = &member[out.consumed..];
    if !tail.is_empty()
        && tail.len() < 4
        && tail.iter().all(|&b| b == 0xFF)
        && (start + member.len()).is_multiple_of(4)
    {
        tail.len()
    } else {
        0
    }
}

/// SDK extension for a signature, used to name unnamed members.
pub fn sig_ext(sig: &str) -> &'static str {
    match sig {
        "NCLR" => "nclr",
        "NCPR" => "ncpr",
        "NCGR" => "ncgr",
        "NCBR" => "ncbr",
        "NSCR" => "nscr",
        "NCER" => "ncer",
        "NANR" => "nanr",
        "NMCR" => "nmcr",
        "NMAR" => "nmar",
        "NENR" => "nenr",
        "NFTR" => "nftr",
        "BMD0" => "nsbmd",
        "BTX0" => "nsbtx",
        "BCA0" => "nsbca",
        "BTP0" => "nsbtp",
        "BTA0" => "nsbta",
        "BMA0" => "nsbma",
        "BVA0" => "nsbva",
        "NARC" => "narc",
        "SDAT" => "sdat",
        "SSEQ" => "sseq",
        "SSAR" => "ssar",
        "SBNK" => "sbnk",
        "SWAR" => "swar",
        "SWAV" => "swav",
        "STRM" => "strm",
        _ => "bin",
    }
}

pub struct Walker<'r> {
    pub rom: &'r [u8],
    pub objs: Vec<Obj>,
}

/// Everything `add` needs to place one stored blob.
struct Place {
    path: String,
    key: String,
    chain: Vec<Value>,
    group: String,
    order: usize,
    name: String,
    parent: Option<usize>,
    meta: Value,
    /// Content already decoded by the container's member codec (layer name, bytes).
    decoded: Option<(&'static str, Vec<u8>)>,
}

impl<'r> Walker<'r> {
    /// Walk the whole image. Filesystem errors are returned; everything below the
    /// filesystem is recorded on the objects instead.
    pub fn walk(rom: &'r [u8]) -> Result<(Self, FileSystem), String> {
        let fs = FileSystem::parse(rom).map_err(|e| e.to_string())?;
        let mut w = Walker {
            rom,
            objs: Vec::new(),
        };
        w.banner();
        for f in fs.files() {
            let (path, name) = match (&f.kind, &f.path) {
                (FileKind::Named, Some(p)) => {
                    (p.clone(), p.rsplit('/').next().unwrap_or(p).to_string())
                }
                (FileKind::Unreferenced, _) => (
                    format!("/<unreferenced>/file_{:04}", f.id),
                    format!("file_{:04}", f.id),
                ),
                _ => continue, // overlays: code, see `ndskit unpack-code`
            };
            let (s, e) = (f.start as usize, f.end as usize);
            if e < s || e > rom.len() {
                continue;
            }
            let dir = path
                .rsplit_once('/')
                .map(|(d, _)| d)
                .unwrap_or("")
                .to_string();
            let place = Place {
                key: safe_path(&path),
                path,
                chain: Vec::new(),
                group: format!("dir:{dir}"),
                order: f.id as usize,
                name,
                parent: None,
                meta: Value::Null,
                decoded: None,
            };
            w.add(Src::Rom(s, e - s), place, 0);
        }
        w.join_split_textures();
        w.join_pack_parts();
        Ok((w, fs))
    }

    /// Walk one standalone file (not a cartridge image) named `name`: the file is the
    /// first object, followed by everything below it.
    pub fn walk_file(data: &'r [u8], name: &str) -> Self {
        let mut w = Walker {
            rom: data,
            objs: Vec::new(),
        };
        let name = name.rsplit(['/', '\\']).next().unwrap_or(name).to_string();
        let path = format!("/{name}");
        let place = Place {
            key: safe_path(&path),
            path,
            chain: Vec::new(),
            group: "dir:".into(),
            order: 0,
            name,
            parent: None,
            meta: Value::Null,
            decoded: None,
        };
        w.add(Src::Rom(0, data.len()), place, 0);
        w.join_split_textures();
        w.join_pack_parts();
        w
    }

    /// Texture files stored in three parts (corpus-derived, one engine): a `BTX0` header
    /// `<stem>.txhdr` whose `fileSize` counts more than it holds, and in the same directory
    /// `<stem>.texd…` (texel data, possibly compressed) and `<stem>.plttd` (palette data)
    /// whose decoded lengths make up exactly the difference. The header object's content
    /// becomes the three joined in that order (`compression` `join:texd+plttd`, the parts
    /// named in `container_meta.joined`); the parts keep their own rows.
    fn join_split_textures(&mut self) {
        let mut by_name: std::collections::HashMap<(&str, &str), usize> =
            std::collections::HashMap::new();
        for (i, o) in self.objs.iter().enumerate() {
            if o.parent.is_none() {
                by_name.insert((o.group.as_str(), o.name.as_str()), i);
            }
        }
        let mut joins = Vec::new();
        for (i, o) in self.objs.iter().enumerate() {
            if o.parent.is_some() || o.ext != "txhdr" || o.sig != "BTX0" {
                continue;
            }
            let head = o.content.bytes(self.rom);
            let Some(declared) = head
                .get(8..12)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            else {
                continue;
            };
            let stem = &o.name[..o.name.len() - ".txhdr".len()];
            let find = |suffix: &str| {
                by_name
                    .get(&(o.group.as_str(), &*format!("{stem}{suffix}")))
                    .copied()
            };
            let Some(texd) = find(".texd")
                .or_else(|| find(".texd.LZ"))
                .or_else(|| find(".texd.lz"))
            else {
                continue;
            };
            let Some(pltt) = find(".plttd") else {
                continue;
            };
            let parts = [i, texd, pltt];
            let total: usize = parts.iter().map(|&j| self.objs[j].content.len()).sum();
            if declared as usize != total || head.len() >= total {
                continue;
            }
            joins.push(parts);
        }
        for [i, texd, pltt] in joins {
            let mut buf = Vec::new();
            for j in [i, texd, pltt] {
                buf.extend_from_slice(self.objs[j].content.bytes(self.rom));
            }
            let n = buf.len();
            let meta = json!({"joined": [self.objs[texd].path, self.objs[pltt].path]});
            let o = &mut self.objs[i];
            o.compression = Some("join:texd+plttd");
            o.content = Src::Buf(Arc::new(buf), 0, n);
            o.meta = meta;
        }
    }

    fn banner(&mut self) {
        let rom = self.rom;
        if rom.len() < 0x6C {
            return;
        }
        let off = u32::from_le_bytes(rom[0x68..0x6C].try_into().unwrap()) as usize;
        if off == 0 || off >= rom.len() {
            return;
        }
        let Some(kind) = ndskit::banner::Kind::sniff(&rom[off..]) else {
            return;
        };
        let len = kind.size().min(rom.len() - off);
        self.objs.push(Obj {
            path: "/<banner>".into(),
            key: "_banner".into(),
            chain: Vec::new(),
            stored: Src::Rom(off, len),
            compression: None,
            content: Src::Rom(off, len),
            group: "banner".into(),
            order: 0,
            name: "banner".into(),
            ext: "bnr".into(),
            sig: "BANNER".into(),
            parent: None,
            meta: Value::Null,
            walk_errors: Vec::new(),
        });
    }

    fn add(&mut self, stored: Src, p: Place, depth: usize) {
        let ext = ext_of(&p.name);
        let data = stored.bytes(self.rom);
        let mut walk_errors = Vec::new();
        let (compression, content) = if let Some((m, out)) = p.decoded {
            let n = out.len();
            (Some(m), Src::Buf(Arc::new(out), 0, n))
        } else if is_nftr_prefixed(data) {
            (Some(NFTR_PREFIX), stored.slice(4, data.len() - 4))
        } else if depth < MAX_DEPTH {
            match decompress(data, &ext) {
                Some((m, out)) => {
                    let n = out.len();
                    (Some(m), Src::Buf(Arc::new(out), 0, n))
                }
                None => (None, stored.clone()),
            }
        } else {
            (None, stored.clone())
        };
        let sig = sniff(content.bytes(self.rom));
        let key = if p.name.is_empty() {
            format!("{}.{}", p.key, sig_ext(&sig))
        } else {
            p.key
        };
        let idx = self.objs.len();
        self.objs.push(Obj {
            path: p.path,
            key,
            chain: p.chain,
            stored,
            compression,
            content,
            group: p.group,
            order: p.order,
            name: p.name,
            ext,
            sig: sig.clone(),
            parent: p.parent,
            meta: p.meta,
            walk_errors: Vec::new(),
        });
        if depth + 1 >= MAX_DEPTH {
            return;
        }
        // An archive signature without a NITRO-System file header is an engine file that
        // shares the four characters; it is not recursed into.
        let framed = super::decode::nitro_byte_order(self.objs[idx].content.bytes(self.rom));
        // A cartridge image inside a file (a download-play child, a nested `.srl`) is an
        // image: its filesystem is walked like the top-level one.
        if is_child_rom(self.objs[idx].content.bytes(self.rom), &self.objs[idx].name) {
            if let Err(e) = self.child_rom(idx, depth) {
                walk_errors.push(e);
            }
            self.objs[idx].walk_errors.extend(walk_errors);
            return;
        }
        let r = match sig.as_str() {
            "NARC" if framed => self.narc(idx, depth),
            "SDAT" if framed => self.sdat(idx, depth),
            "NARC" | "SDAT" => Ok(()),
            "TBND" => self.tbnd(idx, depth),
            "ARCH" | "KAPH" | "XapA" | "LINK" => self.engine_archive(idx, depth),
            "RLE!" => self.rle_blocks(idx, depth),
            _ => {
                self.concat(idx, depth);
                Ok(())
            }
        };
        if let Err(e) = r {
            walk_errors.push(e);
        }
        self.objs[idx].walk_errors.extend(walk_errors);
    }

    /// The files and banner of a cartridge image held by object `idx`: `#rom:<path>`
    /// (unreferenced files `#rom:/<unreferenced>/file_<id>`), chain step
    /// `{"rom_file": id, "path": ..}`, and `#rom:/<banner>`; overlays are code (see
    /// `ndskit unpack-code`). The object records the image's header facts as
    /// `container_meta.cartridge`.
    fn child_rom(&mut self, idx: usize, depth: usize) -> Result<(), String> {
        let content = self.objs[idx].content.clone();
        let data = content.bytes(self.rom);
        let header = ndskit::rom::Header::parse(data).map_err(|e| format!("ROM: header: {e}"))?;
        let fs = FileSystem::parse(data).map_err(|e| format!("ROM: filesystem: {e}"))?;
        let chain = self.member_chain(idx);
        let (ppath, pkey) = (self.objs[idx].path.clone(), self.objs[idx].key.clone());
        let mut files = 0usize;
        // The banner, as the top-level walk reads it.
        let boff = header.banner_offset as usize;
        if boff != 0 && boff < data.len() {
            if let Some(kind) = ndskit::banner::Kind::sniff(&data[boff..]) {
                let len = kind.size().min(data.len() - boff);
                let mut ch = chain.clone();
                ch.push(json!({"rom_banner": boff}));
                self.objs.push(Obj {
                    path: format!("{ppath}#rom:/<banner>"),
                    key: format!("{pkey}/_banner"),
                    chain: ch,
                    stored: content.slice(boff, len),
                    compression: None,
                    content: content.slice(boff, len),
                    group: format!("obj:{idx}:banner"),
                    order: 0,
                    name: "banner".into(),
                    ext: "bnr".into(),
                    sig: "BANNER".into(),
                    parent: Some(idx),
                    meta: Value::Null,
                    walk_errors: Vec::new(),
                });
            }
        }
        for f in fs.files() {
            let (path, name) = match (&f.kind, &f.path) {
                (FileKind::Named, Some(p)) => {
                    (p.clone(), p.rsplit('/').next().unwrap_or(p).to_string())
                }
                (FileKind::Unreferenced, _) => (
                    format!("/<unreferenced>/file_{:04}", f.id),
                    format!("file_{:04}", f.id),
                ),
                _ => continue,
            };
            let (s, e) = (f.start as usize, f.end as usize);
            if e < s || e > data.len() {
                continue;
            }
            let dir = path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            let mut ch = chain.clone();
            ch.push(json!({"rom_file": f.id, "path": path}));
            let place = Place {
                key: format!("{pkey}/{}", safe_path(&path)),
                path: format!("{ppath}#rom:{path}"),
                chain: ch,
                group: format!("obj:{idx}:dir:{dir}"),
                order: f.id as usize,
                name,
                parent: Some(idx),
                meta: Value::Null,
                decoded: None,
            };
            self.add(content.slice(s, e - s), place, depth + 1);
            files += 1;
        }
        self.objs[idx].meta = json!({"cartridge": {
            "title": header.title, "game_code": header.game_code, "maker_code": header.maker_code,
            "revision": header.revision, "files": files,
        }});
        Ok(())
    }

    /// The chain prefix for members of object `idx`.
    fn member_chain(&self, idx: usize) -> Vec<Value> {
        let o = &self.objs[idx];
        let mut c = o.chain.clone();
        if let Some(m) = o.compression {
            c.push(json!({"c": m}));
        }
        c
    }

    fn narc(&mut self, idx: usize, depth: usize) -> Result<(), String> {
        let content = self.objs[idx].content.clone();
        let data = content.bytes(self.rom);
        let narc = ndskit::narc::Narc::parse(data).map_err(|e| format!("NARC: {e}"))?;
        let base = narc.image_offset().map_err(|e| format!("NARC: {e}"))?;
        let members: Vec<(u16, Option<String>, usize, usize)> = narc
            .members()
            .map(|m| {
                (
                    m.id,
                    m.path.map(str::to_owned),
                    m.start as usize,
                    m.data.len(),
                )
            })
            .collect();
        let chain = self.member_chain(idx);
        let (ppath, pkey) = (self.objs[idx].path.clone(), self.objs[idx].key.clone());
        for (id, name, start, len) in members {
            let off = base + start;
            if off + len > content.len() {
                continue;
            }
            let leaf = name
                .as_deref()
                .map(|n| n.rsplit('/').next().unwrap_or(n).to_string())
                .unwrap_or_default();
            let mut step = json!({"narc": id});
            if let Some(n) = &name {
                step["name"] = json!(n);
            }
            let mut ch = chain.clone();
            ch.push(step);
            let key = match &name {
                Some(n) => {
                    let (dir, base) = n
                        .trim_start_matches('/')
                        .rsplit_once('/')
                        .unwrap_or(("", n.trim_start_matches('/')));
                    let d = safe_path(dir);
                    let leafk = format!("{id:04}_{}", safe_component(base));
                    if d.is_empty() {
                        format!("{pkey}/{leafk}")
                    } else {
                        format!("{pkey}/{d}/{leafk}")
                    }
                }
                None => format!("{pkey}/{id:04}"),
            };
            let place = Place {
                path: match &name {
                    Some(n) => format!("{ppath}#{id}:{n}"),
                    None => format!("{ppath}#{id}"),
                },
                key,
                chain: ch,
                group: format!("obj:{idx}"),
                order: id as usize,
                name: leaf,
                parent: Some(idx),
                meta: Value::Null,
                decoded: None,
            };
            self.add(content.slice(off, len), place, depth + 1);
        }
        Ok(())
    }

    /// Split a buffer of back-to-back NITRO-System files: every file's `fileSize` ends
    /// exactly where the next well-formed header starts. The object becomes a `CONCAT`
    /// container and each file a member (`#<k>`, chain step `{"concat": k, "offset": o}`);
    /// bytes after the last file that start no header stay with the last member.
    fn concat(&mut self, idx: usize, depth: usize) {
        let content = self.objs[idx].content.clone();
        let data = content.bytes(self.rom);
        let mut parts: Vec<(usize, usize)> = Vec::new();
        let mut off = 0;
        while off < data.len() {
            let d = &data[off..];
            if !ndskit::nitro::looks_like_nitro(d) {
                break;
            }
            let fs = u32::from_le_bytes(d[8..12].try_into().unwrap()) as usize;
            if fs < 16 {
                break;
            }
            parts.push((off, fs));
            off += fs;
        }
        if parts.len() < 2 {
            return;
        }
        // Leftover bytes that start no header belong to the last file.
        if let Some(last) = parts.last_mut() {
            last.1 = data.len() - last.0;
        }
        self.objs[idx].sig = "CONCAT".into();
        let chain = self.member_chain(idx);
        let (ppath, pkey) = (self.objs[idx].path.clone(), self.objs[idx].key.clone());
        for (k, (start, len)) in parts.into_iter().enumerate() {
            let mut ch = chain.clone();
            ch.push(json!({"concat": k, "offset": start}));
            let place = Place {
                path: format!("{ppath}#{k}"),
                key: format!("{pkey}/{k:04}"),
                chain: ch,
                group: format!("obj:{idx}"),
                order: k,
                name: String::new(),
                parent: Some(idx),
                meta: Value::Null,
                decoded: None,
            };
            self.add(content.slice(start, len), place, depth + 1);
        }
    }

    /// `TBND` bundle members: `#<k>:<TAG>`, chain step `{"tbnd": k, "tag": .., "offset": o}`,
    /// named after the bundle with the tag as extension (so the parts pair by name).
    fn tbnd(&mut self, idx: usize, depth: usize) -> Result<(), String> {
        let content = self.objs[idx].content.clone();
        let members = tbnd_members(content.bytes(self.rom))
            .ok_or_else(|| "TBND: member table does not frame the file".to_string())?;
        let chain = self.member_chain(idx);
        let o = &self.objs[idx];
        let (ppath, pkey) = (o.path.clone(), o.key.clone());
        let stem = o.name.split('.').next().unwrap_or("member").to_string();
        for (k, (tag, start, len)) in members.into_iter().enumerate() {
            let tag = String::from_utf8_lossy(&tag).into_owned();
            let pad = ff_padding(&content.bytes(self.rom)[start..start + len], start);
            let len = len - pad;
            let mut ch = chain.clone();
            let mut step = json!({"tbnd": k, "tag": tag, "offset": start});
            if pad > 0 {
                step["pad_ff"] = json!(pad);
            }
            ch.push(step);
            let leaf = format!("{stem}.{}", tag.trim_matches('.').to_ascii_lowercase());
            let place = Place {
                path: format!("{ppath}#{k}:{tag}"),
                key: format!("{pkey}/{k:02}_{}", safe_component(&leaf)),
                chain: ch,
                group: format!("obj:{idx}"),
                order: k,
                name: leaf,
                parent: Some(idx),
                meta: Value::Null,
                decoded: None,
            };
            self.add(content.slice(start, len), place, depth + 1);
        }
        Ok(())
    }

    /// Members of an engine archive (`nds-engine-archive`): `#<index>[:<name>]`, chain
    /// step `{"<kind>": index, "name": .., "offset": o}`; members stored through a codec
    /// arrive decoded, the codec recorded as their compression.
    fn engine_archive(&mut self, idx: usize, depth: usize) -> Result<(), String> {
        use ndskit::engine_archive::{arch, kaph, link, xapa, Member};
        let content = self.objs[idx].content.clone();
        let data = content.bytes(self.rom);
        let sig = self.objs[idx].sig.clone();
        type Decoded = Vec<(Member, Option<Vec<u8>>)>;
        let (kind, members): (&str, Decoded) = match sig.as_str() {
            "ARCH" => {
                // Bytes that merely start with the magic are left alone.
                let Ok(a) = arch::Arch::parse(data) else {
                    return Ok(());
                };
                let ms = a
                    .members()
                    .into_iter()
                    .map(|m| {
                        let dec = m.codec.and_then(|_| arch::decode_member(&m).ok());
                        (m, dec)
                    })
                    .collect();
                ("arch", ms)
            }
            "KAPH" => {
                let Ok(a) = kaph::Kaph::parse(data) else {
                    return Ok(());
                };
                ("kaph", a.members().into_iter().map(|m| (m, None)).collect())
            }
            "LINK" => {
                let Ok(a) = link::Link::parse(data) else {
                    return Ok(());
                };
                ("link", a.members().into_iter().map(|m| (m, None)).collect())
            }
            "XapA" => {
                let Ok(a) = xapa::Xapa::parse(data) else {
                    return Ok(());
                };
                let ms = a
                    .members()
                    .into_iter()
                    .zip(&a.entries)
                    .map(|(m, e)| {
                        let dec = m.codec.and_then(|_| xapa::decode_entry(e).ok());
                        (m, dec)
                    })
                    .collect();
                ("xapa", ms)
            }
            _ => return Ok(()),
        };
        let chain = self.member_chain(idx);
        let (ppath, pkey) = (self.objs[idx].path.clone(), self.objs[idx].key.clone());
        for (m, dec) in members {
            let mut step = json!({kind: m.index, "offset": m.offset});
            if let Some(n) = &m.name {
                step["name"] = json!(n);
            }
            if let Some(c) = m.codec {
                step["codec"] = json!(c);
            }
            let mut ch = chain.clone();
            ch.push(step);
            let leaf = m.name.clone().unwrap_or_default();
            let place = Place {
                path: match &m.name {
                    Some(n) => format!("{ppath}#{}:{n}", m.index),
                    None => format!("{ppath}#{}", m.index),
                },
                key: match &m.name {
                    Some(n) => format!("{pkey}/{:04}_{}", m.index, safe_component(n)),
                    None => format!("{pkey}/{:04}", m.index),
                },
                chain: ch,
                group: format!("obj:{idx}"),
                order: m.index,
                name: leaf,
                parent: Some(idx),
                meta: Value::Null,
                decoded: m.codec.zip(dec),
            };
            self.add(content.slice(m.offset, m.stored.len()), place, depth + 1);
        }
        Ok(())
    }

    /// A `RLE!` file of several blocks: each block (`#<k>`, chain step
    /// `{"rle_block": k, "offset": o}`) is a member, decoded as its own one-block file.
    fn rle_blocks(&mut self, idx: usize, depth: usize) -> Result<(), String> {
        use ndskit::engine_codec::rle::RleFile;
        let content = self.objs[idx].content.clone();
        let Ok(f) = RleFile::parse(content.bytes(self.rom)) else {
            return Ok(());
        };
        if f.blocks.len() < 2 {
            return Ok(());
        }
        let chain = self.member_chain(idx);
        let (ppath, pkey) = (self.objs[idx].path.clone(), self.objs[idx].key.clone());
        for (k, (start, len)) in f.block_ranges().into_iter().enumerate() {
            let mut ch = chain.clone();
            ch.push(json!({"rle_block": k, "offset": start}));
            let place = Place {
                path: format!("{ppath}#{k}"),
                key: format!("{pkey}/{k:04}"),
                chain: ch,
                group: format!("obj:{idx}"),
                order: k,
                name: String::new(),
                parent: Some(idx),
                meta: Value::Null,
                decoded: None,
            };
            self.add(content.slice(start, len), place, depth + 1);
        }
        Ok(())
    }

    /// `PACK` objects split across files (`<name>`, `<name>.f2`, `<name>.f3`, … in one
    /// directory, every part but the last flagged `more`): the first part's content
    /// becomes the joined decoded object (`compression` `pack-join`, the parts named in
    /// `container_meta.joined`); the parts keep their own rows.
    fn join_pack_parts(&mut self) {
        use ndskit::engine_codec::pack::{self, PackFile};
        let mut by_name: std::collections::HashMap<(String, String), usize> =
            std::collections::HashMap::new();
        for (i, o) in self.objs.iter().enumerate() {
            if o.parent.is_none() && o.sig == "PACK" {
                by_name.insert((o.group.clone(), o.name.clone()), i);
            }
        }
        let mut joins = Vec::new();
        for (i, o) in self.objs.iter().enumerate() {
            if o.parent.is_some() || o.sig != "PACK" {
                continue;
            }
            let Ok(first) = PackFile::parse(o.content.bytes(self.rom)) else {
                continue;
            };
            if !first.more {
                continue;
            }
            let mut parts = vec![first];
            let mut idxs = vec![i];
            for k in 2.. {
                let Some(&j) = by_name.get(&(o.group.clone(), pack::part_name(&o.name, k))) else {
                    break;
                };
                let Ok(p) = PackFile::parse(self.objs[j].content.bytes(self.rom)) else {
                    break;
                };
                let more = p.more;
                parts.push(p);
                idxs.push(j);
                if !more {
                    break;
                }
            }
            if let Ok(out) = pack::join(&parts) {
                joins.push((idxs, out));
            }
        }
        for (idxs, out) in joins {
            let n = out.len();
            let names: Vec<Value> = idxs[1..]
                .iter()
                .map(|&j| json!(self.objs[j].path))
                .collect();
            let o = &mut self.objs[idxs[0]];
            o.sig = sniff(&out);
            o.compression = Some("pack-join");
            o.content = Src::Buf(Arc::new(out), 0, n);
            o.meta = json!({"joined": names});
        }
    }

    fn sdat(&mut self, idx: usize, depth: usize) -> Result<(), String> {
        use ndskit::snd::{Sdat, Section};
        let content = self.objs[idx].content.clone();
        let data = content.bytes(self.rom);
        let sdat = Sdat::parse(data).map_err(|e| format!("SDAT: {e}"))?;
        // Name each file image after the first record that uses it.
        let entries = sdat.entries();
        let mut named: Vec<Option<(Section, usize, String)>> = vec![None; sdat.files.len()];
        for e in &entries {
            if let Some(fid) = e.file_id {
                if let Some(slot) = named.get_mut(fid as usize) {
                    if slot.is_none() {
                        *slot = Some((e.section, e.index, e.display_name()));
                    }
                }
            }
        }
        let wave_arc_names: Vec<Option<String>> = sdat
            .symbols
            .as_ref()
            .map(|s| s.section_names(Section::WaveArc))
            .unwrap_or_default();
        let chain = self.member_chain(idx);
        let (ppath, pkey) = (self.objs[idx].path.clone(), self.objs[idx].key.clone());
        let mut owned: Option<Arc<Vec<u8>>> = None;
        for (fid, file) in sdat.files.iter().enumerate() {
            let (section, rec, name) = match &named[fid] {
                Some((s, i, n)) => (Some(*s), Some(*i), n.clone()),
                None => (None, None, format!("FILE_{fid:04}")),
            };
            let sec = section.map(|s| s.name()).unwrap_or("FILE");
            let mut meta =
                json!({"sdat_file_id": fid, "section": sec, "record": rec, "name": name});
            if let (Some(Section::Bank), Some(i)) = (section, rec) {
                if let Some(Some(b)) = sdat.info.banks.get(i) {
                    let arcs: Vec<Value> = b
                        .wave_arc_no
                        .iter()
                        .map(|&n| {
                            if n == 0xFFFF {
                                Value::Null
                            } else {
                                json!({"index": n, "name": wave_arc_names.get(n as usize).cloned().flatten()})
                            }
                        })
                        .collect();
                    meta["wave_arcs"] = json!(arcs);
                }
            }
            if let (Some(Section::SeqArc), Some(i)) = (section, rec) {
                if let Some(names) = sdat.seq_arc_names(i) {
                    meta["seq_names"] = json!(names);
                }
            }
            let (off, len) = (file.offset as usize, file.data.len());
            let src = if off + len <= content.len() && &data[off..off + len] == file.data.as_slice()
            {
                content.slice(off, len)
            } else {
                // Fall back to the parsed copy (concatenated into one buffer).
                let buf = owned.get_or_insert_with(|| {
                    Arc::new(
                        sdat.files
                            .iter()
                            .flat_map(|f| f.data.iter().copied())
                            .collect(),
                    )
                });
                let start: usize = sdat.files[..fid].iter().map(|f| f.data.len()).sum();
                Src::Buf(buf.clone(), start, file.data.len())
            };
            let ext = section.and_then(|s| s.file_extension()).unwrap_or("bin");
            let leaf = format!("{name}.{ext}");
            let mut ch = chain.clone();
            ch.push(json!({"sdat": fid, "name": format!("{sec}/{name}")}));
            let place = Place {
                path: format!("{ppath}#sdat:{sec}/{name}"),
                key: format!(
                    "{pkey}/{}/{fid:04}_{}",
                    safe_component(sec),
                    safe_component(&leaf)
                ),
                chain: ch,
                group: format!("obj:{idx}"),
                order: fid,
                name: leaf,
                parent: Some(idx),
                meta,
                decoded: None,
            };
            self.add(src, place, depth + 1);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lz11(data: &[u8]) -> Vec<u8> {
        compress::encode(0x11, data).unwrap()
    }

    #[test]
    fn tbnd_members_frame_exactly_and_strip_ff_padding() {
        let a = lz11(b"RNAN member bytes, repeated repeated repeated");
        let b = lz11(b"RLCN palette");
        let mut f = b"TBND".to_vec();
        f.extend_from_slice(&2u32.to_le_bytes());
        let first = 8 + 16;
        let mut second = first + a.len();
        let pad = (4 - second % 4) % 4;
        second += pad;
        for (tag, off) in [(b"NANR", first), (b"NCLR", second)] {
            f.extend_from_slice(tag);
            f.extend_from_slice(&(off as u32).to_le_bytes());
        }
        f.extend_from_slice(&a);
        f.extend(std::iter::repeat_n(0xFF, pad));
        f.extend_from_slice(&b);
        let m = tbnd_members(&f).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!((m[0].1, m[1].1), (first, second));
        let p0 = ff_padding(&f[m[0].1..m[0].1 + m[0].2], m[0].1);
        assert_eq!(p0, pad);
        // A table whose first offset is not the table end is not a bundle.
        let mut bad = f.clone();
        bad[12..16].copy_from_slice(&(first as u32 + 4).to_le_bytes());
        assert!(tbnd_members(&bad).is_none());
    }

    #[test]
    fn nftr_prefix_needs_a_font_behind_it() {
        assert!(is_nftr_prefixed(b"nftrRTFN\xff\xfe\x00\x01"));
        assert!(!is_nftr_prefixed(b"nftrRGCN\xff\xfe\x00\x01"));
    }

    #[test]
    fn both_lz77_wrapper_shapes_expand() {
        let plain = b"message text message text message text".repeat(200);
        for shape in [wrapped::Wrapper::Plain, wrapped::Wrapper::Chunked] {
            let w = wrapped::encode(shape, &plain).unwrap();
            let (name, out) = decompress(&w, "bin").unwrap();
            assert_eq!((name, out.as_slice()), (shape.name(), plain.as_slice()));
        }
    }

    #[test]
    fn a_word_table_that_begins_like_a_stream_header_is_plain_data() {
        // 0x11, 0x10, 0x13, 0 as words decode as an extended LZ77 stream only if the
        // last copy may run past the declared size.
        let words: Vec<u8> = [0x11u32, 0x10, 0x13, 0]
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        assert!(decompress(&words, "bin").is_none());
        // A real stream of the same method still expands.
        let plain = b"abcabcabcabcabcabcabcabc".repeat(8);
        let enc = compress::encode(0x11, &plain).unwrap();
        assert_eq!(decompress(&enc, "bin"), Some(("lz11", plain)));
    }
}
