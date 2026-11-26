//! Block journal: the device is divided into equal blocks; each written block carries one
//! chunk of a numbered logical file.
//!
//! Block layout (`B` = block size, `N` = block count, little-endian):
//!
//! | offset | size | field |
//! |---|---|---|
//! | 0 | 4 | magic |
//! | 4 | 1 | generation toggle (one of two values) |
//! | 5 | 1 | version |
//! | 6 | 1 | sum8 of the block, computed with +6 = 0x00 and +7 = 0xFF |
//! | 7 | 1 | complement of +6 |
//! | 8 | 4 | write counter (newest generation wins) |
//! | 12 | 1 | chunk index within the file |
//! | 13 | 1 | file id |
//! | 14 | 2 | byte offset of this chunk in the file |
//! | 16 | 4·N | per-block wear counters |
//! | 16+4N | 2 | data length |
//! | 18+4N | len | data |
//! | B−1−N | N | block map (file id per block, 0xFF = free) — chunk 0 of the map file only |
//! | B−1 | 1 | complement of the toggle (the other toggle value) |
//!
//! Layout parameters (`layout` in a field map):
//! `{"block_bytes", "blocks", "magic": {"hex"|"ascii"}, "version", "toggles": [a, b],
//!   "block_map_file"?: id}`.
//!
//! A block is valid when its magic, version, toggle pair and sum pair hold, its data fits,
//! and (with a block map) the map names its file. A block the map marks free is ignored.
//! Among valid blocks with the same file and chunk the highest write counter is loaded.
//! Without the map file's chunk 0 the journal has no block map and is rejected.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{bytes_at, Error, Result};
use serde_json::Value as Json;
use alloc::collections::BTreeMap;

use super::{hex_u, req, signature_bytes, Gaps};
use crate::checksum::{Algorithm, Site};
use crate::field::{hex, FieldDef, FieldType, Region, Span};
use crate::report::{Check, CheckKind, Report, Unit, UnitState, Verdict};
use crate::{region_err, Detection, Family, SaveFormat};

const TOGGLE: usize = 4;
const VERSION: usize = 5;
const SUM: usize = 6;
const COUNTER: usize = 8;
const CHUNK: usize = 12;
const FILE: usize = 13;
const DATA_OFFSET: usize = 14;
const WEAR: usize = 16;
const FREE: u8 = 0xFF;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalLayout {
    pub block_bytes: usize,
    pub blocks: usize,
    pub magic: Vec<u8>,
    pub version: u8,
    pub toggles: [u8; 2],
    /// The file whose chunk 0 carries the block map.
    pub block_map_file: Option<u8>,
}

impl JournalLayout {
    pub fn from_json(v: &Json) -> Result<Self> {
        let t = super::req_arr(v, "toggles")?;
        let tog = |i: usize| -> Result<u8> {
            super::json_u64(t.get(i))
                .and_then(|x| u8::try_from(x).ok())
                .ok_or_else(|| Error::Malformed("layout: bad toggles".into()))
        };
        let l = Self {
            block_bytes: req(v, "block_bytes")?,
            blocks: req(v, "blocks")?,
            magic: signature_bytes(
                v.get("magic")
                    .ok_or_else(|| Error::Malformed("layout: missing magic".into()))?,
            )?,
            version: u8::try_from(req(v, "version")?)
                .map_err(|_| Error::Malformed("layout: version exceeds a byte".into()))?,
            toggles: [tog(0)?, tog(1)?],
            block_map_file: match v.get("block_map_file") {
                None | Some(Json::Null) => None,
                Some(_) => Some(
                    u8::try_from(req(v, "block_map_file")?)
                        .map_err(|_| Error::Malformed("layout: bad block_map_file".into()))?,
                ),
            },
        };
        if l.magic.len() != 4 {
            return Err(Error::Malformed(
                "layout: journal magic must be 4 bytes".into(),
            ));
        }
        if l.blocks == 0 || l.blocks >= 255 || l.block_bytes < l.data_start() + 2 + l.blocks {
            return Err(Error::Malformed(
                "layout: block geometry is inconsistent".into(),
            ));
        }
        Ok(l)
    }

    fn length_at(&self) -> usize {
        WEAR + 4 * self.blocks
    }

    fn data_start(&self) -> usize {
        self.length_at() + 2
    }

    fn map_at(&self) -> usize {
        self.block_bytes - 1 - self.blocks
    }

    fn capacity(&self, holder: bool) -> usize {
        if holder {
            self.map_at() - self.data_start()
        } else {
            self.block_bytes - 1 - self.data_start()
        }
    }

    fn is_holder(&self, file: u8, chunk: u8) -> bool {
        self.block_map_file == Some(file) && chunk == 0
    }
}

/// Parsed block header.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Header {
    magic: [u8; 4],
    toggle: u8,
    version: u8,
    sum: u8,
    nsum: u8,
    counter: u32,
    chunk: u8,
    file: u8,
    data_offset: u16,
    wear: Vec<u32>,
    data_length: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Block {
    Erased,
    /// Not a journal block (wrong magic or impossible length): kept verbatim.
    Raw(Vec<u8>),
    Used {
        h: Header,
        data: Vec<u8>,
        slack: Vec<u8>,
        map: Option<Vec<u8>>,
        complement: u8,
    },
}

#[derive(Debug, Clone)]
struct Model {
    blocks: Vec<Block>,
    tail: Gaps,
}

/// What [`BlockJournal`] knows about one block.
#[derive(Debug, Clone, Copy)]
struct Entry {
    n: usize,
    file: u8,
    chunk: u8,
    counter: u32,
    data_offset: usize,
    data_length: usize,
    valid: bool,
}

pub struct BlockJournal {
    layout: JournalLayout,
    device: Option<usize>,
    fields: Vec<FieldDef>,
}

impl BlockJournal {
    pub fn new(layout: JournalLayout, device: Option<usize>, map: Vec<FieldDef>) -> Result<Self> {
        let l = &layout;
        let mut fields = vec![
            FieldDef::new("header.magic", "chunk:*", 0, FieldType::Bytes(4))
                .rule(&format!("== {}", hex(&l.magic))),
            FieldDef::new("header.toggle", "chunk:*", TOGGLE, FieldType::U8).rule(&format!(
                "one of 0x{:02x}/0x{:02x}; the last block byte holds the other",
                l.toggles[0], l.toggles[1]
            )),
            FieldDef::new("header.version", "chunk:*", VERSION, FieldType::U8)
                .rule(&format!("== 0x{:02x}", l.version)),
            FieldDef::new("header.sum", "chunk:*", SUM, FieldType::U8)
                .rule("sum8 pair over the block"),
            FieldDef::new("header.sum_complement", "chunk:*", SUM + 1, FieldType::U8)
                .rule("== !header.sum"),
            FieldDef::new("header.write_counter", "chunk:*", COUNTER, FieldType::U32)
                .meaning("save generation; the highest counter of a chunk is loaded"),
            FieldDef::new("header.chunk_index", "chunk:*", CHUNK, FieldType::U8)
                .rule("chunk 0 of the block-map file must exist"),
            FieldDef::new("header.file_id", "chunk:*", FILE, FieldType::U8)
                .rule("== the block map entry for this block"),
            FieldDef::new("header.data_offset", "chunk:*", DATA_OFFSET, FieldType::U16)
                .meaning("byte offset of this chunk within its file"),
            FieldDef::new(
                "header.wear",
                "chunk:*",
                WEAR,
                FieldType::Bytes(4 * l.blocks),
            )
            .meaning("u32 write count per block"),
            FieldDef::new(
                "header.data_length",
                "chunk:*",
                l.length_at(),
                FieldType::U16,
            )
            .meaning("bytes of file data in this block"),
            FieldDef::new(
                "header.toggle_complement",
                "chunk:*",
                l.block_bytes - 1,
                FieldType::U8,
            )
            .rule("== the toggle value header.toggle does not hold"),
        ];
        if let Some(f) = l.block_map_file {
            fields.push(
                FieldDef::new(
                    "block_map",
                    &format!("chunk:{f}.0"),
                    l.map_at(),
                    FieldType::Bytes(l.blocks),
                )
                .rule("file id per block; 0xff = free"),
            );
        }
        for f in map {
            if fields.iter().any(|g| g.path == f.path) {
                return Err(Error::Malformed(format!(
                    "map field {} shadows a family field",
                    f.path
                )));
            }
            fields.push(f);
        }
        Ok(Self {
            layout,
            device,
            fields,
        })
    }

    fn block<'a>(&self, data: &'a [u8], n: usize) -> Option<&'a [u8]> {
        let bb = self.layout.block_bytes;
        data.get(n * bb..(n + 1) * bb)
    }

    fn site(&self, n: usize) -> Site {
        let base = n * self.layout.block_bytes;
        Site::new(
            Algorithm::Sum8Pair,
            base + SUM,
            base..base + self.layout.block_bytes,
        )
    }

    /// Header fields of a block that has the magic and a length that fits.
    fn entry(&self, data: &[u8], n: usize) -> Option<Entry> {
        let l = &self.layout;
        let b = self.block(data, n)?;
        if b[..4] != l.magic[..] {
            return None;
        }
        let file = b[FILE];
        let chunk = b[CHUNK];
        let len = usize::from(u16::from_le_bytes([b[l.length_at()], b[l.length_at() + 1]]));
        if len > l.capacity(l.is_holder(file, chunk)) {
            return None;
        }
        let toggle_ok = b[TOGGLE] != b[l.block_bytes - 1]
            && l.toggles.contains(&b[TOGGLE])
            && l.toggles.contains(&b[l.block_bytes - 1]);
        let valid =
            b[VERSION] == l.version && toggle_ok && self.site(n).verify(data).unwrap_or(false);
        Some(Entry {
            n,
            file,
            chunk,
            counter: u32::from_le_bytes([
                b[COUNTER],
                b[COUNTER + 1],
                b[COUNTER + 2],
                b[COUNTER + 3],
            ]),
            data_offset: usize::from(u16::from_le_bytes([b[DATA_OFFSET], b[DATA_OFFSET + 1]])),
            data_length: len,
            valid,
        })
    }

    fn entries(&self, data: &[u8]) -> Vec<Entry> {
        (0..self.layout.blocks)
            .filter_map(|n| self.entry(data, n))
            .collect()
    }

    /// The block map from the newest valid holder block.
    fn block_map<'a>(&self, data: &'a [u8], entries: &[Entry]) -> Option<(usize, &'a [u8])> {
        let f = self.layout.block_map_file?;
        let holder = entries
            .iter()
            .filter(|e| e.valid && e.file == f && e.chunk == 0)
            .max_by_key(|e| e.counter)?;
        let at = holder.n * self.layout.block_bytes + self.layout.map_at();
        Some((holder.n, &data[at..at + self.layout.blocks]))
    }

    /// The block loaded for each (file, chunk): the newest valid block the map does not
    /// mark free, or, when none is valid, the newest block carrying that header.
    fn pick(&self, data: &[u8]) -> BTreeMap<(u8, u8), Entry> {
        let entries = self.entries(data);
        let map = self.block_map(data, &entries).map(|(_, m)| m.to_vec());
        let live = |e: &Entry| e.valid && map.as_ref().is_none_or(|m| m[e.n] == e.file);
        let mut out: BTreeMap<(u8, u8), Entry> = BTreeMap::new();
        for e in &entries {
            let k = (e.file, e.chunk);
            let better = match out.get(&k) {
                None => true,
                Some(cur) => (live(e), e.counter) > (live(cur), cur.counter),
            };
            if better {
                out.insert(k, *e);
            }
        }
        out
    }

    fn parse(&self, data: &[u8]) -> Result<Model> {
        let l = &self.layout;
        let end = l.blocks * l.block_bytes;
        if data.len() < end {
            return Err(Error::Truncated {
                offset: 0,
                needed: end,
                available: data.len(),
            });
        }
        let mut blocks = Vec::with_capacity(l.blocks);
        for n in 0..l.blocks {
            let b = &data[n * l.block_bytes..(n + 1) * l.block_bytes];
            blocks.push(if b.iter().all(|&x| x == FREE) {
                Block::Erased
            } else if self.entry(data, n).is_none() {
                Block::Raw(b.to_vec())
            } else {
                let u32_at = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
                let h = Header {
                    magic: [b[0], b[1], b[2], b[3]],
                    toggle: b[TOGGLE],
                    version: b[VERSION],
                    sum: b[SUM],
                    nsum: b[SUM + 1],
                    counter: u32_at(COUNTER),
                    chunk: b[CHUNK],
                    file: b[FILE],
                    data_offset: u16::from_le_bytes([b[DATA_OFFSET], b[DATA_OFFSET + 1]]),
                    wear: (0..l.blocks).map(|i| u32_at(WEAR + 4 * i)).collect(),
                    data_length: u16::from_le_bytes([b[l.length_at()], b[l.length_at() + 1]]),
                };
                let holder = l.is_holder(h.file, h.chunk);
                let ds = l.data_start();
                let de = ds + usize::from(h.data_length);
                let se = if holder {
                    l.map_at()
                } else {
                    l.block_bytes - 1
                };
                Block::Used {
                    data: b[ds..de].to_vec(),
                    slack: b[de..se].to_vec(),
                    map: holder.then(|| b[l.map_at()..l.block_bytes - 1].to_vec()),
                    complement: b[l.block_bytes - 1],
                    h,
                }
            });
        }
        Ok(Model {
            blocks,
            tail: Gaps::capture(data, core::slice::from_mut(&mut (0..end))),
        })
    }

    fn emit(&self, m: &Model, len: usize) -> Vec<u8> {
        let l = &self.layout;
        let mut out = vec![0u8; len];
        m.tail.emit(&mut out);
        for (n, blk) in m.blocks.iter().enumerate() {
            let b = &mut out[n * l.block_bytes..(n + 1) * l.block_bytes];
            match blk {
                Block::Erased => b.fill(FREE),
                Block::Raw(r) => b.copy_from_slice(r),
                Block::Used {
                    h,
                    data,
                    slack,
                    map,
                    complement,
                } => {
                    b[..4].copy_from_slice(&h.magic);
                    b[TOGGLE] = h.toggle;
                    b[VERSION] = h.version;
                    b[SUM] = h.sum;
                    b[SUM + 1] = h.nsum;
                    b[COUNTER..COUNTER + 4].copy_from_slice(&h.counter.to_le_bytes());
                    b[CHUNK] = h.chunk;
                    b[FILE] = h.file;
                    b[DATA_OFFSET..DATA_OFFSET + 2].copy_from_slice(&h.data_offset.to_le_bytes());
                    for (i, w) in h.wear.iter().enumerate() {
                        b[WEAR + 4 * i..WEAR + 4 * i + 4].copy_from_slice(&w.to_le_bytes());
                    }
                    let la = l.length_at();
                    b[la..la + 2].copy_from_slice(&h.data_length.to_le_bytes());
                    let ds = l.data_start();
                    b[ds..ds + data.len()].copy_from_slice(data);
                    let ss = ds + data.len();
                    b[ss..ss + slack.len()].copy_from_slice(slack);
                    if let Some(map) = map {
                        b[l.map_at()..l.map_at() + map.len()].copy_from_slice(map);
                    }
                    b[l.block_bytes - 1] = *complement;
                }
            }
        }
        out
    }

    fn unit(&self, data: &[u8], n: usize, map: Option<&[u8]>) -> Unit {
        let l = &self.layout;
        let base = n * l.block_bytes;
        let b = &data[base..base + l.block_bytes];
        let name = format!("block{n}");
        let span = base..base + l.block_bytes;
        if b.iter().all(|&x| x == FREE) {
            let mut u = Unit::new(&name, span, vec![]);
            u.state = UnitState::Erased;
            u.selected = false;
            return u;
        }
        let mut checks = vec![Check::bytes(
            "magic",
            CheckKind::Magic,
            base,
            data,
            &l.magic,
        )];
        if b[..4] == l.magic[..] {
            checks.push(Check::value(
                "version",
                CheckKind::Version,
                base + VERSION,
                1,
                hex_u(u64::from(b[VERSION]), 1),
                hex_u(u64::from(l.version), 1),
                b[VERSION] == l.version,
            ));
            let (t, c) = (b[TOGGLE], b[l.block_bytes - 1]);
            let mut tc = Check::value(
                "toggle",
                CheckKind::Toggle,
                base + TOGGLE,
                1,
                format!("{t:02x}/{c:02x}"),
                format!(
                    "{:02x}/{:02x} or {:02x}/{:02x}",
                    l.toggles[0], l.toggles[1], l.toggles[1], l.toggles[0]
                ),
                t != c && l.toggles.contains(&t) && l.toggles.contains(&c),
            );
            tc.covers
                .push(base + l.block_bytes - 1..base + l.block_bytes);
            checks.push(tc);
            checks.push(Check::checksum("sum", &self.site(n), data));
            let file = b[FILE];
            let len = u16::from_le_bytes([b[l.length_at()], b[l.length_at() + 1]]);
            let cap = l.capacity(l.is_holder(file, b[CHUNK]));
            checks.push(Check::value(
                "data_length",
                CheckKind::Structure,
                base + l.length_at(),
                2,
                format!("{len}"),
                format!("<= {cap}"),
                usize::from(len) <= cap,
            ));
            if let Some(map) = map {
                let mut mc = Check::value(
                    "block_map",
                    CheckKind::Structure,
                    base + FILE,
                    1,
                    hex_u(u64::from(file), 1),
                    hex_u(u64::from(map[n]), 1),
                    map[n] == file || map[n] == FREE,
                );
                mc.covers.push(base + CHUNK..base + CHUNK + 1);
                checks.push(mc);
            }
        }
        let mut u = Unit::new(&name, span, checks);
        if u.state == UnitState::Valid && map.is_some_and(|m| m[n] == FREE) {
            u.state = UnitState::Empty;
        }
        u
    }
}

impl SaveFormat for BlockJournal {
    fn family(&self) -> Family {
        Family::BlockJournal
    }

    fn detect(&self, data: &[u8]) -> Detection {
        let size_ok = self.device.is_none_or(|d| d == data.len());
        Detection::from_report(&self.verify(data), size_ok)
    }

    fn verify(&self, data: &[u8]) -> Report {
        let l = &self.layout;
        let mut notes = Vec::new();
        if data.len() < l.blocks * l.block_bytes {
            return Report {
                family: Family::BlockJournal.name(),
                verdict: Verdict::Unrecognised,
                units: vec![],
                notes: vec![format!(
                    "image is {} bytes; the journal needs {}",
                    data.len(),
                    l.blocks * l.block_bytes
                )],
            };
        }
        let entries = self.entries(data);
        let map = self.block_map(data, &entries);
        let mut units: Vec<Unit> = (0..l.blocks)
            .map(|n| self.unit(data, n, map.map(|(_, m)| m)))
            .collect();
        let picked = self.pick(data);
        for u in units.iter_mut() {
            if u.state != UnitState::Valid {
                u.selected = false;
            }
        }
        for e in picked.values() {
            let u = &mut units[e.n];
            u.selected = u.state == UnitState::Valid;
        }
        for u in units.iter_mut() {
            if u.state == UnitState::Valid && !u.selected {
                notes.push(format!("{}: superseded by a newer generation", u.name));
            }
        }
        let any_magic = units.iter().any(|u| {
            u.checks
                .first()
                .is_some_and(|c| c.kind == CheckKind::Magic && c.ok)
        });
        let mut verdict = if !any_magic {
            notes.push("no block carries the journal magic".into());
            Verdict::Unrecognised
        } else {
            Verdict::Valid
        };
        if any_magic {
            if let Some(f) = l.block_map_file {
                let ok = map.is_some();
                let holder_at = map.map_or(0, |(n, _)| n * l.block_bytes + FILE);
                units.push(Unit::new(
                    "files",
                    0..l.blocks * l.block_bytes,
                    vec![Check::value(
                        "block_map_present",
                        CheckKind::Structure,
                        holder_at,
                        1,
                        if ok {
                            format!("block{}", map.map_or(0, |m| m.0))
                        } else {
                            "none".into()
                        },
                        format!("a valid block with file {f} chunk 0"),
                        ok,
                    )],
                ));
                if !ok {
                    verdict = Verdict::Invalid;
                }
            }
            for u in &units {
                if u.state != UnitState::Invalid || u.name == "files" {
                    continue;
                }
                let n: usize = u.name["block".len()..].parse().unwrap_or(usize::MAX);
                let key = self.entry(data, n).map(|e| (e.file, e.chunk));
                let covered = key.is_some_and(|k| {
                    picked
                        .get(&k)
                        .is_some_and(|e| e.n != n && units[e.n].state == UnitState::Valid)
                });
                if covered {
                    if verdict == Verdict::Valid {
                        verdict = Verdict::Recoverable;
                    }
                } else {
                    verdict = Verdict::Invalid;
                }
            }
        }
        Report {
            family: Family::BlockJournal.name(),
            verdict,
            units,
            notes,
        }
    }

    fn fields(&self) -> &[FieldDef] {
        &self.fields
    }

    fn instances(&self, data: &[u8], pattern: &str) -> Vec<String> {
        match pattern {
            "chunk:*" => self
                .pick(data)
                .keys()
                .map(|(f, c)| format!("{f}.{c}"))
                .collect(),
            _ => vec![],
        }
    }

    fn resolve(&self, data: &[u8], region: &str) -> Result<Region> {
        let l = &self.layout;
        if region == "image" {
            return Ok(Region::single(0, data.len()));
        }
        let picked = self.pick(data);
        if let Some(id) = region.strip_prefix("file:") {
            let id: u8 = id.parse().map_err(|_| region_err(region))?;
            let spans: Vec<Span> = picked
                .iter()
                .filter(|((f, _), _)| *f == id)
                .map(|(_, e)| Span {
                    at: e.data_offset,
                    abs: e.n * l.block_bytes + l.data_start(),
                    len: e.data_length,
                })
                .collect();
            if spans.is_empty() {
                return Err(Error::Malformed(format!("journal has no file {id}")));
            }
            return Ok(Region { spans });
        }
        if let Some(fc) = region.strip_prefix("chunk:") {
            let (f, c) = fc.split_once('.').ok_or_else(|| region_err(region))?;
            let k = (
                f.parse().map_err(|_| region_err(region))?,
                c.parse().map_err(|_| region_err(region))?,
            );
            let e = picked
                .get(&k)
                .ok_or_else(|| Error::Malformed(format!("journal has no chunk {fc}")))?;
            return Ok(Region::single(e.n * l.block_bytes, l.block_bytes));
        }
        Err(region_err(region))
    }

    fn fix(&self, data: &mut [u8]) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for n in 0..self.layout.blocks {
            let Some(b) = self.block(data, n) else {
                break;
            };
            if b[..4] == self.layout.magic[..] && self.site(n).write(data)? {
                out.push(format!("block{n}: sum"));
            }
        }
        Ok(out)
    }

    fn rewrite(&self, data: &[u8]) -> Result<Vec<u8>> {
        let m = self.parse(data)?;
        Ok(self.emit(&m, data.len()))
    }

    fn contents(&self, data: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut ids: Vec<u8> = self.pick(data).keys().map(|k| k.0).collect();
        ids.dedup();
        ids.into_iter()
            .filter_map(|id| Some((format!("file:{id}"), self.file_bytes(data, id).ok()?)))
            .collect()
    }
}

impl BlockJournal {
    /// Concatenated content of a logical file (its loaded chunks in offset order).
    pub fn file_bytes(&self, data: &[u8], id: u8) -> Result<Vec<u8>> {
        let r = self.resolve(data, &format!("file:{id}"))?;
        let mut spans = r.spans.clone();
        spans.sort_by_key(|s| s.at);
        let mut out = Vec::new();
        for s in spans {
            let b = bytes_at(data, s.abs, s.len)?;
            let end = s.at + s.len;
            if out.len() < end {
                out.resize(end, 0);
            }
            out[s.at..end].copy_from_slice(b);
        }
        Ok(out)
    }
}
