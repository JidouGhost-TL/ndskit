//! Unpack a cartridge image into parts and a manifest.
//!
//! The image becomes an ordered list of regions that covers every byte: the header
//! (with every layout-derived field and checksum zeroed, so pack must re-derive them),
//! the static modules, the name, allocation and overlay tables (as structure, not bytes),
//! the banner, every file, the TWL regions, and the gaps between them (a fill byte, or a
//! raw part when the gap holds data). Each file becomes a node tree: compression layers
//! (stored stream + decoded child), NARC and SDAT archives (layout + members), runs of
//! back-to-back NITRO files, and nested cartridge images, down to leaves whose bytes are
//! parts. A container whose members do not rebuild it exactly is kept as a leaf and
//! recorded as a fallback.

use ndskit::compress::{self, backward, wrapped, DEFAULT_MAX_OUTPUT};
use ndskit::fs::{FileKind, FileSystem, Processor};
use ndskit::narc::{NameTableLayout, Narc, TailPolicy};
use ndskit::rom::Header;
use ndskit::snd::sdat::FileLayout;
use ndskit::snd::Sdat;
use serde_json::{json, Value};

use super::model::*;
use super::pack::{self, Level};
use super::store::{hex, Parts};
use crate::assets::walk;

#[derive(Default)]
pub struct Stats {
    pub leaves: u64,
    pub leaf_bytes: u64,
    pub compressed: u64,
    pub narc: u64,
    pub narc_explicit: u64,
    pub sdat: u64,
    pub sdat_explicit: u64,
    pub concat: u64,
    pub roms: u64,
    pub regions: u64,
    pub raw_gaps: u64,
    pub raw_gap_bytes: u64,
    /// Containers kept as leaves because their members did not rebuild them.
    pub fallbacks: Vec<Value>,
    /// Objects that looked like a container but did not parse (kept as leaves).
    pub parse_errors: Vec<Value>,
}

pub struct Unpacker<'p> {
    pub parts: &'p mut Parts,
    pub stats: Stats,
}

struct Reg {
    start: usize,
    end: usize,
    v: Value,
}

fn ext_of(name: &str) -> String {
    walk::ext_of(name)
}

/// Undo one compression layer: `(method, decoded, stored bytes after the stream)`.
fn decompress(data: &[u8], ext: &str) -> Option<(String, Vec<u8>, usize)> {
    // Engine wrappers the asset walker treats as containers are layers here, so their
    // streams are re-encoded at level 2: a `PACK` part of a split object decodes to its
    // own bytes, and an `RLE!` file of several blocks to the blocks back to back.
    use ndskit::engine_codec::{layer, pack, rle};
    if (pack::is_pack(data) || rle::is_rle(data)) && walk::decompress(data, ext).is_none() {
        let name = if pack::is_pack(data) { "pack" } else { "rle!" };
        if let Some(Ok(out)) = layer::decode(name, data) {
            return Some((name.to_string(), out, 0));
        }
    }
    if let Some(shape) = wrapped::detect(data) {
        if let Ok((shape, out)) = wrapped::decode(data, DEFAULT_MAX_OUTPUT) {
            if wrapped::encode(shape, &out).is_ok() {
                return Some((shape.name().to_string(), out, 0));
            }
        }
        let _ = shape;
    }
    let (m, out) = walk::decompress(data, ext)?;
    // Bytes the strict probe allowed after a tagged stream (zero alignment padding).
    let tail = match m {
        "blz" | "zlib" | "LZ77+lz10" => 0,
        _ => compress::decode(data, DEFAULT_MAX_OUTPUT)
            .map(|o| data.len() - o.consumed)
            .unwrap_or(0),
    };
    Some((m.to_string(), out, tail))
}

/// A cartridge image inside a file (a download-play child, a nested `.srl`); the asset
/// walker recurses into the same ones.
fn is_child_rom(data: &[u8], name: &str) -> bool {
    walk::is_child_rom(data, name)
}

/// Back-to-back NITRO-System files (as `assets` splits them).
fn concat_parts(data: &[u8]) -> Option<Vec<(usize, usize)>> {
    let mut parts = Vec::new();
    let mut off = 0;
    while off < data.len() {
        let d = &data[off..];
        if !ndskit::nitro::looks_like_nitro(d) {
            break;
        }
        let fs = u32_at(d, 8) as usize;
        if fs < 16 {
            break;
        }
        parts.push((off, fs));
        off += fs;
    }
    if parts.len() < 2 {
        return None;
    }
    if let Some(last) = parts.last_mut() {
        last.1 = data.len() - last.0;
    }
    Some(parts)
}

impl<'p> Unpacker<'p> {
    pub fn new(parts: &'p mut Parts) -> Self {
        Self {
            parts,
            stats: Stats::default(),
        }
    }

    fn leaf(&mut self, data: &[u8], name: &str, path: &str, code: bool) -> Result<Value, String> {
        self.stats.leaves += 1;
        self.stats.leaf_bytes += data.len() as u64;
        let part = self.parts.put(data)?;
        let mut v = json!({"kind": "leaf", "part": part, "len": data.len(), "path": path});
        if code {
            v["code"] = json!(true);
        } else {
            v["name"] = json!(name);
        }
        Ok(v)
    }

    /// Check that `v` rebuilds `data` exactly at level 1; otherwise keep a leaf.
    fn checked(
        &mut self,
        v: Value,
        data: &[u8],
        name: &str,
        path: &str,
        what: &str,
    ) -> Result<Value, String> {
        let rebuilt = pack::Packer::new(self.parts, Level::One).build(&v);
        match rebuilt {
            Ok(b) if b == data => Ok(v),
            Ok(b) => {
                let first = b
                    .iter()
                    .zip(data)
                    .position(|(a, c)| a != c)
                    .unwrap_or(b.len().min(data.len()));
                self.stats.fallbacks.push(json!({"path": path, "container": what,
                    "reason": format!("rebuilt {} bytes vs {} stored, first difference at 0x{first:x}", b.len(), data.len())}));
                self.leaf(data, name, path, false)
            }
            Err(e) => {
                self.stats.fallbacks.push(
                    json!({"path": path, "container": what, "reason": format!("rebuild failed: {e}")}),
                );
                self.leaf(data, name, path, false)
            }
        }
    }

    /// The node tree for one stored object.
    pub fn node(
        &mut self,
        data: &[u8],
        name: &str,
        path: &str,
        depth: usize,
    ) -> Result<Value, String> {
        if depth >= MAX_DEPTH {
            return self.leaf(data, name, path, false);
        }
        if let Some((method, out, tail)) = decompress(data, &ext_of(name)) {
            let child = self.node(&out, name, path, depth + 1)?;
            let stored = self.parts.put(data)?;
            self.stats.compressed += 1;
            return Ok(
                json!({"kind": "compressed", "method": method, "stored": stored,
                "len": data.len(), "tail": tail, "path": path, "child": child}),
            );
        }
        let sig = walk::sniff(data);
        match sig.as_str() {
            "NARC" => match Narc::parse(data) {
                Ok(n) => {
                    let v = self.narc(&n, path, depth)?;
                    return self.checked(v, data, name, path, "NARC");
                }
                Err(e) => self
                    .stats
                    .parse_errors
                    .push(json!({"path": path, "format": "NARC", "error": e.to_string()})),
            },
            "SDAT" => match Sdat::parse(data) {
                Ok(s) => {
                    let v = self.sdat(s, path, depth)?;
                    return self.checked(v, data, name, path, "SDAT");
                }
                Err(e) => self
                    .stats
                    .parse_errors
                    .push(json!({"path": path, "format": "SDAT", "error": e.to_string()})),
            },
            _ => {}
        }
        if is_child_rom(data, name) {
            match self.rom(data, path, depth + 1) {
                Ok(m) => {
                    self.stats.roms += 1;
                    let v = json!({"kind": "rom", "path": path, "rom": m});
                    return self.checked(v, data, name, path, "ROM");
                }
                Err(e) => self
                    .stats
                    .parse_errors
                    .push(json!({"path": path, "format": "ROM", "error": e})),
            }
        }
        if let Some(parts) = concat_parts(data) {
            let mut members = Vec::new();
            for (k, (s, n)) in parts.into_iter().enumerate() {
                members.push(self.node(&data[s..s + n], "", &format!("{path}#{k}"), depth + 1)?);
            }
            self.stats.concat += 1;
            return Ok(json!({"kind": "concat", "path": path, "members": members}));
        }
        self.leaf(data, name, path, false)
    }

    fn narc(&mut self, n: &Narc, path: &str, depth: usize) -> Result<Value, String> {
        let mut members = Vec::with_capacity(n.len());
        for m in n.members() {
            let leaf = m
                .path
                .map(|p| p.rsplit('/').next().unwrap_or(p).to_string())
                .unwrap_or_default();
            let mpath = match m.path {
                Some(p) => format!("{path}#{}:{p}", m.id),
                None => format!("{path}#{}", m.id),
            };
            members.push(self.node(m.data, &leaf, &mpath, depth + 1)?);
        }
        self.stats.narc += 1;
        let canonical = n.header_extension.is_empty()
            && n.slack.is_empty()
            && n.trailing.is_empty()
            && n.fat_reserved == 0
            && matches!(n.fnt_layout, NameTableLayout::Canonical { .. });
        let mut v = json!({"kind": "narc", "path": path, "version": n.version,
            "fnt": fnt_json(&n.fnt), "members": members});
        if let Some(l) = canonical.then(|| n.detect_layout()).flatten() {
            v["layout"] = json!({"alignment": l.alignment, "padding": l.padding,
                "tail": match l.tail { TailPolicy::Aligned => "aligned", TailPolicy::Unpadded => "unpadded" },
                "byte_order": l.byte_order});
            return Ok(v);
        }
        // Explicit: every stored byte that is not a member, as recorded structure.
        self.stats.narc_explicit += 1;
        let fnt_payload = n.fnt_payload().map_err(|e| e.to_string())?;
        let mut covered = vec![false; n.image.len()];
        for e in &n.fat.entries {
            for c in &mut covered[e.start as usize..e.end as usize] {
                *c = true;
            }
        }
        let mut gaps = Vec::new();
        let mut i = 0;
        while i < covered.len() {
            if covered[i] {
                i += 1;
                continue;
            }
            let s = i;
            while i < covered.len() && !covered[i] {
                i += 1;
            }
            gaps.push(json!([s, hex(&n.image[s..i])]));
        }
        v["explicit"] = json!({
            "byte_order": n.byte_order,
            "header_extension": hex(&n.header_extension),
            "fat_reserved": n.fat_reserved,
            "fnt_payload": self.parts.put(&fnt_payload)?,
            "fat": n.fat.entries.iter().map(|e| json!([e.start, e.end])).collect::<Vec<_>>(),
            "image_len": n.image.len(),
            "gaps": gaps,
            "slack": hex(&n.slack),
            "trailing": hex(&n.trailing),
        });
        Ok(v)
    }

    fn sdat(&mut self, s: Sdat, path: &str, depth: usize) -> Result<Value, String> {
        let names = sdat_names(&s);
        let mut members = Vec::with_capacity(s.files.len());
        for (fid, f) in s.files.iter().enumerate() {
            let (sec, name, ext) = &names[fid];
            members.push(self.node(
                &f.data,
                &format!("{name}.{ext}"),
                &format!("{path}#sdat:{sec}/{name}"),
                depth + 1,
            )?);
        }
        self.stats.sdat += 1;
        let layout = match &s.file_layout {
            FileLayout::Aligned(a) => json!({"aligned": a}),
            FileLayout::Explicit { offsets, payload } => {
                self.stats.sdat_explicit += 1;
                let mut skel = payload.clone();
                for (o, f) in offsets.iter().zip(&s.files) {
                    let o = *o as usize;
                    skel[o..o + f.data.len()].fill(0);
                }
                json!({"explicit": {"offsets": offsets, "payload": self.parts.put(&skel)?}})
            }
        };
        // The archive with empty file images: header, symbols, info and FAT words.
        let mut skeleton = s;
        for f in &mut skeleton.files {
            f.data.clear();
        }
        skeleton.file_layout = FileLayout::Aligned(4);
        let skel = skeleton.to_bytes().map_err(|e| e.to_string())?;
        Ok(
            json!({"kind": "sdat", "path": path, "skeleton": self.parts.put(&skel)?,
            "layout": layout, "members": members}),
        )
    }

    /// The region list of one cartridge image.
    pub fn rom(&mut self, image: &[u8], path: &str, depth: usize) -> Result<Value, String> {
        let h = Header::parse(image).map_err(|e| e.to_string())?;
        // A top-level image whose header points at tables that do not parse (erased
        // flash, a tool template's stale offsets) is modelled without a file system: the
        // static modules and banner as usual, the table fields kept as stored and every
        // other byte carried as data.
        let (fs, fs_error) = match FileSystem::parse(image) {
            Ok(fs) => (fs, None),
            Err(e) if depth == 0 => (FileSystem::without_tables(h.clone()), Some(e.to_string())),
            Err(e) => return Err(e.to_string()),
        };
        let tables_ok = fs_error.is_none();
        let twl = h.unit_code & 0x02 != 0;
        let mut regs: Vec<Reg> = Vec::new();
        // NTR images from later SDKs also fill the 0x200..0x1000 extension (digests and
        // a signature); the header then spans it, carried as stored bytes.
        let extended = !twl
            && image
                .get(nds_rom_header_len()..TWL_HEADER_LEN)
                .is_some_and(|b| b.iter().any(|&c| c != 0));
        let hlen = if twl || extended {
            TWL_HEADER_LEN
        } else {
            nds_rom_header_len()
        };
        let mut hlen = hlen.min(image.len());

        // Header with the derived fields zeroed (cut to `hlen` once the regions are known).
        let mut hdr = image[..hlen].to_vec();
        let mut derived: Vec<&str> = Vec::new();
        let mut zero = |hdr: &mut Vec<u8>, at: usize, n: usize, what: &'static str| {
            hdr[at..at + n].fill(0);
            derived.push(what);
        };
        if h.arm9.size > 0 {
            zero(&mut hdr, ARM9_ROM_OFFSET, 4, "arm9_rom_offset");
            zero(&mut hdr, ARM9_SIZE, 4, "arm9_size");
        }
        if h.arm7.size > 0 {
            zero(&mut hdr, ARM7_ROM_OFFSET, 4, "arm7_rom_offset");
            zero(&mut hdr, ARM7_SIZE, 4, "arm7_size");
        }
        let tables = [
            ("fnt", FNT_REGION, h.file_name_table),
            ("fat", FAT_REGION, h.file_allocation_table),
            ("ovt9", OVT9_REGION, h.arm9_overlays),
            ("ovt7", OVT7_REGION, h.arm7_overlays),
        ];
        for (name, at, t) in tables {
            if tables_ok && t.size > 0 {
                zero(&mut hdr, at, 8, name);
            }
        }
        let secure_ok = image.len() >= SECURE_AREA.end
            && ndskit::banner::crc16(&image[SECURE_AREA]) == u16_at(image, SECURE_CRC);
        if secure_ok {
            zero(&mut hdr, SECURE_CRC, 2, "secure_crc");
        }
        if h.logo_crc16_ok {
            zero(&mut hdr, LOGO_CRC, 2, "logo_crc");
        }
        if h.header_crc16_ok {
            zero(&mut hdr, HEADER_CRC, 2, "header_crc");
        }

        // Static modules.
        if h.arm9.size > 0 {
            let (s, e) = (
                h.arm9.rom_offset as usize,
                (h.arm9.rom_offset + h.arm9.size) as usize,
            );
            let body = image.get(s..e).ok_or("ARM9 outside the image")?;
            let trailer = image.get(e..(e + 12).min(image.len())).unwrap_or(&[]);
            let v = self.arm9(body, trailer, h.arm9.ram_address, path)?;
            regs.push(Reg {
                start: s,
                end: e,
                v: json!({"kind": "arm9", "node": v}),
            });
            if trailer.len() == 12 && u32_at(trailer, 0) == backward::MODULE_PARAMS_MAGIC[0] {
                regs.push(Reg {
                    start: e,
                    end: e + 12,
                    v: json!({"kind": "arm9_footer", "follows": true,
                        "words": [u32_at(trailer, 0), u32_at(trailer, 4), u32_at(trailer, 8)]}),
                });
            }
        }
        if h.arm7.size > 0 {
            let (s, e) = (
                h.arm7.rom_offset as usize,
                (h.arm7.rom_offset + h.arm7.size) as usize,
            );
            let body = image.get(s..e).ok_or("ARM7 outside the image")?;
            let v = self.leaf(body, "arm7.bin", &format!("{path}/<arm7>"), true)?;
            regs.push(Reg {
                start: s,
                end: e,
                v: json!({"kind": "arm7", "node": v}),
            });
        }
        // Tables.
        let fnt_slice =
            |t: ndskit::rom::Table| &image[t.offset as usize..(t.offset + t.size) as usize];
        let t = h.file_name_table;
        if tables_ok && t.size > 0 {
            let raw = fnt_slice(t);
            let canon = fs.fnt.is_canonical() && fs.fnt.to_bytes().ok().as_deref() == Some(raw);
            let v = if canon {
                json!({"kind": "fnt", "tree": fnt_json(&fs.fnt)})
            } else {
                json!({"kind": "fnt", "part": self.parts.put(raw)?, "len": raw.len()})
            };
            regs.push(Reg {
                start: t.offset as usize,
                end: (t.offset + t.size) as usize,
                v,
            });
        }
        let t = h.file_allocation_table;
        if tables_ok && t.size > 0 {
            regs.push(Reg {
                start: t.offset as usize,
                end: (t.offset + t.size) as usize,
                v: json!({"kind": "fat", "count": fs.fat.len()}),
            });
        }
        for (proc_, t, entries) in [
            (9, h.arm9_overlays, &fs.arm9_overlays),
            (7, h.arm7_overlays, &fs.arm7_overlays),
        ] {
            if tables_ok && t.size > 0 {
                regs.push(Reg {
                    start: t.offset as usize,
                    end: (t.offset + t.size) as usize,
                    v: json!({"kind": "ovt", "proc": proc_,
                        "records": entries.iter().map(ovt_json).collect::<Vec<_>>()}),
                });
            }
        }
        // Banner.
        if h.banner_offset != 0 && (h.banner_offset as usize) < image.len() {
            let off = h.banner_offset as usize;
            // The stored kind, not only the version byte: a later version number over a
            // shorter banner would otherwise claim bytes of the region that follows.
            let len = ndskit::banner::Kind::stored(&image[off..])
                .map(|k| k.size())
                .unwrap_or(0x840)
                .min(image.len() - off);
            derived.push("banner_offset");
            hdr[BANNER_OFFSET..BANNER_OFFSET + 4].fill(0);
            let mut v = self.leaf(
                &image[off..off + len],
                "banner.bin",
                &format!("{path}/<banner>"),
                false,
            )?;
            v["sig"] = json!("BANNER");
            regs.push(Reg {
                start: off,
                end: off + len,
                v: json!({"kind": "banner", "node": v}),
            });
        }
        // TWL regions.
        if twl && image.len() >= 0x200 {
            for (name, off_at, size_at) in [
                ("arm9i", TWL_ARM9I_OFFSET, TWL_ARM9I_SIZE),
                ("arm7i", TWL_ARM7I_OFFSET, TWL_ARM7I_SIZE),
                ("digest1", TWL_DIGEST1, TWL_DIGEST1 + 4),
                ("digest2", TWL_DIGEST2, TWL_DIGEST2 + 4),
            ] {
                let (o, n) = (
                    u32_at(image, off_at) as usize,
                    u32_at(image, size_at) as usize,
                );
                if n == 0 || o + n > image.len() {
                    continue;
                }
                hdr[off_at..off_at + 4].fill(0);
                hdr[size_at..size_at + 4].fill(0);
                derived.push(name);
                let v = self.leaf(&image[o..o + n], name, &format!("{path}/<{name}>"), true)?;
                regs.push(Reg {
                    start: o,
                    end: o + n,
                    v: json!({"kind": "twl", "name": name, "node": v}),
                });
            }
        }

        // Files, one region per distinct extent.
        let mut by_extent: std::collections::BTreeMap<(u32, u32), Vec<u16>> = Default::default();
        for f in fs.files() {
            if f.end > f.start {
                by_extent.entry((f.start, f.end)).or_default().push(f.id);
            }
        }
        for ((s, e), ids) in by_extent {
            let f = fs.file(ids[0]).unwrap();
            let data = &image[s as usize..e as usize];
            let (name, fpath) = match (&f.path, f.kind) {
                (Some(p), _) => (
                    p.rsplit('/').next().unwrap_or(p).to_string(),
                    format!("{path}{p}"),
                ),
                (None, FileKind::Overlay { processor, index }) => (
                    String::new(),
                    format!("{path}/<overlay{} {index}>", &processor.label()[3..]),
                ),
                (None, _) => (String::new(), format!("{path}/<file {}>", f.id)),
            };
            let mut v = json!({"kind": "file", "ids": ids});
            let node = match fs.overlay_of(f) {
                Some(ov) => {
                    let p = match f.kind {
                        FileKind::Overlay {
                            processor: Processor::Arm9,
                            index,
                        } => json!([9, index]),
                        FileKind::Overlay { index, .. } => json!([7, index]),
                        _ => Value::Null,
                    };
                    v["overlay"] = p;
                    self.overlay(data, ov, &fpath)?
                }
                None => self.node(data, &name, &fpath, depth)?,
            };
            v["node"] = node;
            regs.push(Reg {
                start: s as usize,
                end: e as usize,
                v,
            });
        }

        regs.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
        // Extents inside another region (a FAT entry aliasing part of a file or a system
        // block) become aliases of that region; any other overlap is not modelled.
        let mut placed: Vec<Reg> = Vec::new();
        let mut aliases: Vec<Value> = Vec::new();
        let mut nested_tables: Vec<Value> = Vec::new();
        for r in regs {
            // An uncompressed ARM9 module whose header size runs past the start of a
            // region that does not fit inside it (files stored after a module size that
            // covers them only in part): the module region stops where that region
            // starts, its header fields kept as stored, and what it covered before the
            // cut stays nested in it.
            let last = placed.len().wrapping_sub(1);
            if let Some(prev) = placed.last_mut() {
                let straddles = r.start < prev.end && r.end > prev.end;
                let is_arm9 = prev.v["kind"] == "arm9";
                let keep = r.start - prev.start.min(r.start);
                let nested_fit = aliases.iter().all(|a| {
                    a["of"].as_u64() != Some(last as u64)
                        || a["rel"].as_u64().unwrap_or(0) + a["len"].as_u64().unwrap_or(0)
                            <= keep as u64
                }) && nested_tables.iter().all(|t| {
                    t["offset"].as_u64().unwrap_or(0) + t["len"].as_u64().unwrap_or(0)
                        <= r.start as u64
                });
                // A packed module is cut only where its packed stream has already ended.
                let packed_end = prev.v["node"]["compressed_end"]
                    .as_u64()
                    .map(|e| (e as usize).saturating_sub(h.arm9.ram_address as usize));
                if straddles
                    && is_arm9
                    && nested_fit
                    && r.start > prev.start
                    && packed_end.is_none_or(|e| prev.start + e <= r.start)
                {
                    let trailer = &image[r.start..(r.start + 12).min(image.len())];
                    let node = self.arm9(
                        &image[prev.start..r.start],
                        trailer,
                        h.arm9.ram_address,
                        path,
                    )?;
                    let stored_len = prev.end - prev.start;
                    prev.v["node"] = node;
                    prev.v["cut_from"] = json!(stored_len);
                    prev.end = r.start;
                    hdr[ARM9_ROM_OFFSET..ARM9_ROM_OFFSET + 4]
                        .copy_from_slice(&image[ARM9_ROM_OFFSET..ARM9_ROM_OFFSET + 4]);
                    hdr[ARM9_SIZE..ARM9_SIZE + 4].copy_from_slice(&image[ARM9_SIZE..ARM9_SIZE + 4]);
                    derived.retain(|d| *d != "arm9_rom_offset" && *d != "arm9_size");
                }
            }
            if let Some(prev) = placed.last() {
                if r.start < prev.end {
                    let owner = placed
                        .iter()
                        .rposition(|p| p.start <= r.start && r.end <= p.end);
                    match (owner, r.v["kind"].as_str()) {
                        // A table stored inside another region (an overlay table within
                        // the ARM9 module's extent): its bytes come with that region and
                        // its header fields are kept as stored.
                        (Some(_), Some(k @ ("fnt" | "fat" | "ovt"))) => {
                            let (name, at) = match (k, r.v["proc"].as_u64()) {
                                ("fnt", _) => ("fnt", FNT_REGION),
                                ("fat", _) => ("fat", FAT_REGION),
                                (_, Some(9)) => ("ovt9", OVT9_REGION),
                                _ => ("ovt7", OVT7_REGION),
                            };
                            hdr[at..at + 8].copy_from_slice(&image[at..at + 8]);
                            derived.retain(|d| *d != name);
                            nested_tables.push(json!({"table": name, "offset": r.start,
                                "len": r.end - r.start}));
                            continue;
                        }
                        (Some(o), Some("file")) => {
                            for id in r.v["ids"].as_array().cloned().unwrap_or_default() {
                                aliases.push(
                                    json!({"id": id, "of": o, "rel": r.start - placed[o].start,
                                    "len": r.end - r.start}),
                                );
                            }
                            continue;
                        }
                        _ => {
                            return Err(format!(
                                "{} at 0x{:x}..0x{:x} overlaps {} at 0x{:x}..0x{:x}",
                                r.v["kind"], r.start, r.end, prev.v["kind"], prev.start, prev.end
                            ))
                        }
                    }
                }
            }
            placed.push(r);
        }
        // Fix alias owners to final indexes once gaps are inserted: record owner offsets.
        let alias_owner_starts: Vec<usize> = aliases
            .iter()
            .map(|a| placed[a["of"].as_u64().unwrap() as usize].start)
            .collect();

        // The TWL area starts at `twl_ltd_area_rom_offset` (header 0x092) x 512 KiB.
        let twl_area = twl
            .then(|| usize::from(u16_at(image, 0x92)) * 0x80000)
            .filter(|&a| a > 0);
        // Header region first, then gaps between everything.
        let mut out: Vec<Value> = Vec::new();
        let mut cursor = 0usize;
        let push_gap =
            |this: &mut Self, out: &mut Vec<Value>, from: usize, to: usize| -> Result<(), String> {
                if to > from {
                    for g in this.gap(
                        &image[from..to],
                        from,
                        h.total_used_rom_size as usize,
                        twl_area,
                    )? {
                        out.push(g);
                    }
                }
                Ok(())
            };
        // An NTR image with data in 0x200..0x1000 that a region starts inside (a module
        // placed right after the 0x200-byte header) has no header extension.
        let extended = if extended
            && placed
                .first()
                .is_some_and(|r| r.start >= nds_rom_header_len() && r.start < hlen)
        {
            hlen = nds_rom_header_len().min(image.len());
            hdr.truncate(hlen);
            false
        } else {
            extended
        };
        out.push(json!({"kind": "header", "offset": 0, "len": hlen, "extended": extended}));
        cursor = cursor.max(hlen);
        let mut region_index_of_start = std::collections::HashMap::new();
        for r in placed {
            if r.start < cursor {
                return Err(format!(
                    "{} at 0x{:x} overlaps the header",
                    r.v["kind"], r.start
                ));
            }
            push_gap(self, &mut out, cursor, r.start)?;
            let mut v = r.v;
            v["offset"] = json!(r.start);
            v["len"] = json!(r.end - r.start);
            region_index_of_start.insert(r.start, out.len());
            out.push(v);
            cursor = r.end;
        }
        push_gap(self, &mut out, cursor, image.len())?;
        self.stats.regions += out.len() as u64;

        // FAT entries that are not the primary id list of a file region.
        let mut primary = vec![false; fs.fat.len()];
        for r in &out {
            if let Some(ids) = r.get("ids").and_then(Value::as_array) {
                for id in ids {
                    primary[id.as_u64().unwrap() as usize] = true;
                }
            }
        }
        let mut special = Vec::new();
        for (a, owner_start) in aliases.iter().zip(alias_owner_starts) {
            let mut a = a.clone();
            a["of"] = json!(region_index_of_start[&owner_start]);
            primary[a["id"].as_u64().unwrap() as usize] = true;
            special.push(a);
        }
        for (id, e) in fs.fat.entries.iter().enumerate() {
            if primary[id] {
                continue;
            }
            // Empty extents: anchored to the region that starts there, else absolute.
            let mut v = json!({"id": id, "start": e.start, "end": e.end});
            if let Some(&ri) = region_index_of_start.get(&(e.start as usize)) {
                v = json!({"id": id, "at": ri});
            }
            special.push(v);
        }
        // `rom_size`: the end of the last region ending there, else stored explicitly.
        let rs = h.total_used_rom_size as usize;
        // The download-play signature sits at `rom_size` (`card_types.h`); otherwise the
        // last region ending there anchors it.
        let sig = out.iter().position(|r| {
            r["kind"] == "download_signature" && r["offset"].as_u64() == Some(rs as u64)
        });
        let end = out.iter().rposition(|r| {
            r["kind"] != "fill"
                && r["offset"].as_u64().unwrap_or(0) as usize
                    + r["len"].as_u64().unwrap_or(0) as usize
                    == rs
        });
        let rom_size = match (sig, end) {
            (Some(i), _) => json!({"start_of": i}),
            (None, Some(i)) => json!({"end_of": i}),
            (None, None) => json!({"value": rs}),
        };
        if rom_size.get("value").is_none() {
            hdr[ROM_SIZE..ROM_SIZE + 4].fill(0);
            derived.push("rom_size");
        }
        out[0]["part"] = json!(self.parts.put(&hdr)?);
        out[0]["derived"] = json!(derived);
        let mut m = json!({
            "image_len": image.len(),
            "twl": twl,
            "regions": out,
            "fat_special": special,
            "rom_size": rom_size,
        });
        if !nested_tables.is_empty() {
            m["nested_tables"] = json!(nested_tables);
        }
        if let Some(e) = fs_error {
            self.stats
                .parse_errors
                .push(json!({"path": path, "format": "file system", "error": e,
                    "model": "no file system: tables kept as stored, their bytes carried"}));
            m["file_system"] = json!({"parsed": false, "error": e});
        }
        Ok(m)
    }

    fn arm9(&mut self, body: &[u8], trailer: &[u8], ram: u32, path: &str) -> Result<Value, String> {
        let p = format!("{path}/<arm9>");
        let Some(params) = backward::find_module_params(body, trailer, ram) else {
            return self.leaf(body, "arm9.bin", &p, true);
        };
        match backward::decode_arm9(body, ram, &params, DEFAULT_MAX_OUTPUT) {
            Ok(Some(decoded)) => {
                let end = (params.compressed_end - ram) as usize;
                let footer = backward::Footer::parse(&body[..end]).map_err(|e| e.to_string())?;
                let child = self.leaf(&decoded, "arm9.bin", &p, true)?;
                self.stats.compressed += 1;
                Ok(
                    json!({"kind": "arm9", "stored": self.parts.put(body)?, "len": body.len(),
                    "ram": ram, "params_offset": params.offset, "compressed_end": params.compressed_end,
                    "raw_prefix": end - footer.packed_len as usize, "path": p, "child": child}),
                )
            }
            _ => self.leaf(body, "arm9.bin", &p, true),
        }
    }

    fn overlay(
        &mut self,
        data: &[u8],
        ov: &ndskit::fs::OverlayEntry,
        path: &str,
    ) -> Result<Value, String> {
        if ov.is_compressed() {
            if let Ok(decoded) =
                backward::decode_overlay(ov.compressed_size, ov.ram_size, data, DEFAULT_MAX_OUTPUT)
            {
                let child = self.leaf(&decoded, "", path, true)?;
                self.stats.compressed += 1;
                let cs = ov.compressed_size as usize;
                return Ok(
                    json!({"kind": "backward", "stored": self.parts.put(data)?, "len": data.len(),
                    "packed_len": cs, "file_id": ov.file_id, "path": path, "child": child}),
                );
            }
        }
        self.leaf(data, "", path, true)
    }

    /// Classify a gap: a uniform fill, or data (a raw part, with a trailing uniform run
    /// split off as fill). A data run at `rom_size` of the download-play signature size
    /// is labelled as that signature.
    fn gap(
        &mut self,
        g: &[u8],
        at: usize,
        rom_size: usize,
        twl_area: Option<usize>,
    ) -> Result<Vec<Value>, String> {
        let fill = |at: usize, len: usize, b: u8| json!({"kind": "fill", "offset": at, "len": len, "byte": b});
        if g.iter().all(|&b| b == g[0]) {
            return Ok(vec![fill(at, g.len(), g[0])]);
        }
        let mut out = Vec::new();
        let (first, last) = (g[0], g[g.len() - 1]);
        let lead = g.iter().take_while(|&&b| b == first).count();
        let lead = if lead >= 16 { lead } else { 0 };
        let run = g.iter().rev().take_while(|&&b| b == last).count();
        let run = if run >= 16 { run } else { 0 };
        if lead > 0 {
            out.push(fill(at, lead, first));
        }
        let (s, e) = (lead, g.len() - run);
        let data = &g[s..e];
        let label = if at + s == rom_size && data.len() == DOWNLOAD_SIGNATURE_LEN {
            "download_signature"
        } else if Some(at + s) == twl_area {
            "twl_area_prefix"
        } else {
            "raw"
        };
        self.stats.raw_gaps += 1;
        self.stats.raw_gap_bytes += data.len() as u64;
        out.push(json!({"kind": label, "offset": at + s, "len": data.len(), "part": self.parts.put(data)?}));
        if run > 0 {
            out.push(fill(at + e, run, last));
        }
        Ok(out)
    }
}

fn nds_rom_header_len() -> usize {
    ndskit::rom::HEADER_LEN
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

/// Section, record name and extension per SDAT file id (as `assets` names them).
fn sdat_names(s: &Sdat) -> Vec<(String, String, String)> {
    use ndskit::snd::Section;
    let mut named: Vec<Option<(Section, String)>> = vec![None; s.files.len()];
    for e in s.entries() {
        if let Some(fid) = e.file_id {
            if let Some(slot) = named.get_mut(fid as usize) {
                if slot.is_none() {
                    *slot = Some((e.section, e.display_name()));
                }
            }
        }
    }
    named
        .into_iter()
        .enumerate()
        .map(|(fid, n)| match n {
            Some((sec, name)) => (
                sec.name().to_string(),
                name,
                sec.file_extension().unwrap_or("bin").to_string(),
            ),
            None => ("FILE".into(), format!("FILE_{fid:04}"), "bin".into()),
        })
        .collect()
}
