//! Flash directory: a small file system on a FLASH device. One or more superblock copies
//! each hold a directory of named files; file data lives in allocation units elsewhere
//! on the device.
//!
//! Superblock (little-endian): `magic[4]`, `u32 crc32` over the first `superblock_bytes`
//! with the crc field zeroed, `u32 entry count`, then `count` entries of 32 bytes:
//!
//! | offset | size | field |
//! |---|---|---|
//! | 0 | 16 | name, NUL-padded |
//! | 16 | 4 | used length |
//! | 20 | 4 | size class |
//! | 24 | 4 | CRC-32 of the first `used length` data bytes |
//! | 28 | 4 | allocation: low 16 bits × `alloc_unit` = data offset; high 16 bits kept |
//!
//! Files are rewritten copy-on-write into a spare allocation, so the directory entries
//! (not fixed offsets) say where a file's bytes are. The first superblock that passes is
//! loaded; a file whose CRC fails is rejected (the program regenerates it).
//!
//! Layout parameters:
//! `{"superblocks": [offset, ...], "superblock_bytes", "magic": {"ascii"|"hex"},
//!   "alloc_unit"}`.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{bytes_at, u32_at, Error, Result};
use formatkit_layout::{
    FixedRecordTableSpec, IntFieldSpec, NameEncoding, NameFieldSpec, SizeMode, TableParseOptions,
    TableTermination,
};
use serde_json::Value as Json;

use super::{req, req_arr, signature_bytes, Gaps};
use crate::checksum::{Algorithm, Site};
use crate::field::{json_usize, FieldDef, FieldType, Region};
use crate::report::{Check, CheckKind, Report, Unit, UnitState, Verdict};
use crate::{region_err, Detection, Family, SaveFormat};

const CRC: usize = 4;
const COUNT: usize = 8;
const ENTRIES: usize = 12;
const ENTRY: usize = 32;
const NAME: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlashDirLayout {
    pub superblocks: Vec<usize>,
    pub superblock_bytes: usize,
    pub magic: Vec<u8>,
    pub alloc_unit: usize,
}

impl FlashDirLayout {
    pub fn from_json(v: &Json) -> Result<Self> {
        let mut superblocks = Vec::new();
        for s in req_arr(v, "superblocks")? {
            superblocks.push(
                json_usize(Some(s))
                    .ok_or_else(|| Error::Malformed("layout: bad superblock offset".into()))?,
            );
        }
        let l = Self {
            superblocks,
            superblock_bytes: req(v, "superblock_bytes")?,
            magic: signature_bytes(
                v.get("magic")
                    .ok_or_else(|| Error::Malformed("layout: missing magic".into()))?,
            )?,
            alloc_unit: req(v, "alloc_unit")?,
        };
        let spans: Vec<_> = l
            .superblocks
            .iter()
            .map(|&s| s..s + l.superblock_bytes)
            .collect();
        if l.superblocks.is_empty()
            || l.magic.len() != 4
            || l.superblock_bytes < ENTRIES
            || l.alloc_unit == 0
            || super::overlaps(&spans)
        {
            return Err(Error::Malformed(
                "layout: directory geometry is inconsistent".into(),
            ));
        }
        Ok(l)
    }

    fn max_entries(&self) -> usize {
        (self.superblock_bytes - ENTRIES) / ENTRY
    }
}

/// One parsed directory entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    at: usize,
    name: String,
    used: usize,
    data: usize,
}

pub struct FlashDirectory {
    layout: FlashDirLayout,
    device: Option<usize>,
    fields: Vec<FieldDef>,
}

impl FlashDirectory {
    pub fn new(layout: FlashDirLayout, device: Option<usize>, map: Vec<FieldDef>) -> Result<Self> {
        let mut fields = vec![
            FieldDef::new("superblock.magic", "superblock:*", 0, FieldType::Bytes(4))
                .rule(&format!("== {}", crate::field::hex(&layout.magic))),
            FieldDef::new("superblock.crc", "superblock:*", CRC, FieldType::U32).rule(&format!(
                "crc32-ieee over 0x{:x} bytes with this field zeroed",
                layout.superblock_bytes
            )),
            FieldDef::new("superblock.count", "superblock:*", COUNT, FieldType::U32)
                .rule(&format!("<= {}", layout.max_entries())),
            FieldDef::new("entry.name", "entry:*", 0, FieldType::Text(NAME)),
            FieldDef::new("entry.used_len", "entry:*", 16, FieldType::U32)
                .meaning("bytes of file data covered by the CRC"),
            FieldDef::new("entry.size_class", "entry:*", 20, FieldType::U32),
            FieldDef::new("entry.crc", "entry:*", 24, FieldType::U32)
                .rule("crc32-ieee of the first used_len data bytes"),
            FieldDef::new("entry.alloc", "entry:*", 28, FieldType::U32).meaning(&format!(
                "low 16 bits x 0x{:x} = data offset",
                layout.alloc_unit
            )),
        ];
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

    fn sb_site(&self, sb: usize) -> Site {
        Site::new(
            Algorithm::Crc32Ieee { zero_field: true },
            sb + CRC,
            sb..sb + self.layout.superblock_bytes,
        )
    }

    /// The directory of the superblock at `sb`, if its magic and count are sane.
    fn dir(&self, data: &[u8], sb: usize) -> Option<Vec<Entry>> {
        let l = &self.layout;
        if bytes_at(data, sb, 4).ok()? != &l.magic[..] || data.len() < sb + l.superblock_bytes {
            return None;
        }
        let count = u32_at(data, sb + COUNT).ok()? as usize;
        if count > l.max_entries() {
            return None;
        }
        let spec = FixedRecordTableSpec::new(
            ENTRY,
            sb + ENTRIES,
            l.max_entries(),
            Some(IntFieldSpec::u32_le(28).masked(0, 0xFFFF)),
            SizeMode::Stored(IntFieldSpec::u32_le(16)),
            TableTermination::Counted(count),
        )
        .with_name_field(NameFieldSpec::new(0, NAME, NameEncoding::NulTerminated))
        .with_offset_unit(l.alloc_unit as u64);
        let rows = spec
            .parse_with(data, TableParseOptions::new().with_carrier_len(u64::MAX))
            .ok()?;
        let out = rows
            .into_iter()
            .map(|row| Entry {
                at: row.record_offset,
                name: row
                    .name
                    .as_deref()
                    .unwrap_or(&[])
                    .iter()
                    .map(|&b| char::from(b))
                    .collect(),
                used: row.size as usize,
                data: row.offset as usize,
            })
            .collect();
        Some(out)
    }

    fn file_site(&self, data: &[u8], e: &Entry) -> Option<Site> {
        let end = e.data.checked_add(e.used)?;
        (end <= data.len()).then(|| {
            Site::new(
                Algorithm::Crc32Ieee { zero_field: false },
                e.at + 24,
                e.data..end,
            )
        })
    }

    fn sb_ok(&self, data: &[u8], sb: usize) -> bool {
        self.dir(data, sb).is_some() && self.sb_site(sb).verify(data).unwrap_or(false)
    }

    /// The superblock the reader loads: the first that passes, else the first that parses.
    fn loaded(&self, data: &[u8]) -> Option<usize> {
        let sbs = &self.layout.superblocks;
        sbs.iter()
            .copied()
            .find(|&s| self.sb_ok(data, s))
            .or_else(|| sbs.iter().copied().find(|&s| self.dir(data, s).is_some()))
    }

    fn entry(&self, data: &[u8], name: &str) -> Result<Entry> {
        let sb = self
            .loaded(data)
            .ok_or_else(|| Error::Malformed("no superblock parses".into()))?;
        self.dir(data, sb)
            .unwrap_or_default()
            .into_iter()
            .find(|e| e.name == name)
            .ok_or_else(|| Error::Malformed(format!("no file {name:?}")))
    }
}

impl SaveFormat for FlashDirectory {
    fn family(&self) -> Family {
        Family::FlashDirectory
    }

    fn detect(&self, data: &[u8]) -> Detection {
        let size_ok = self.device.is_none_or(|d| d == data.len());
        Detection::from_report(&self.verify(data), size_ok)
    }

    fn verify(&self, data: &[u8]) -> Report {
        let l = &self.layout;
        let fam = Family::FlashDirectory.name();
        let mut units = Vec::new();
        let mut notes = Vec::new();
        let loaded = self.loaded(data);
        let mut sb_valid = Vec::new();
        let mut files_bad = false;
        for (i, &sb) in l.superblocks.iter().enumerate() {
            let name = format!("superblock{i}");
            if data.len() < sb + l.superblock_bytes {
                notes.push(format!("{name}: beyond the image"));
                sb_valid.push(false);
                continue;
            }
            let mut checks = vec![Check::bytes("magic", CheckKind::Magic, sb, data, &l.magic)];
            let count = u32_at(data, sb + COUNT).unwrap_or(u32::MAX) as usize;
            checks.push(Check::value(
                "count",
                CheckKind::Structure,
                sb + COUNT,
                4,
                format!("{count}"),
                format!("<= {}", l.max_entries()),
                count <= l.max_entries(),
            ));
            checks.push(Check::checksum("crc", &self.sb_site(sb), data));
            let mut u = Unit::new(&name, sb..sb + l.superblock_bytes, checks);
            if data[sb..sb + l.superblock_bytes].iter().all(|&b| b == 0xFF) {
                u.state = UnitState::Erased;
            }
            u.selected = loaded == Some(sb);
            sb_valid.push(u.state == UnitState::Valid);
            units.push(u);
            for e in self.dir(data, sb).unwrap_or_default() {
                if e.used == 0 {
                    continue;
                }
                let fname = format!("superblock{i}/{}", e.name);
                let check = match self.file_site(data, &e) {
                    Some(s) => Check::checksum("crc", &s, data),
                    None => Check::value(
                        "extent",
                        CheckKind::Structure,
                        e.at + 28,
                        4,
                        format!("0x{:x}+0x{:x}", e.data, e.used),
                        format!("within 0x{:x}", data.len()),
                        false,
                    ),
                };
                let mut fu = Unit::new(&fname, e.data..e.data + e.used, vec![check]);
                fu.selected = loaded == Some(sb);
                if fu.selected && fu.state == UnitState::Invalid {
                    files_bad = true;
                }
                units.push(fu);
            }
        }
        let verdict = if !sb_valid.iter().any(|&v| v) {
            if units.iter().any(|u| u.checks.first().is_some_and(|c| c.ok)) {
                Verdict::Invalid
            } else {
                Verdict::Unrecognised
            }
        } else if files_bad {
            Verdict::Invalid
        } else if sb_valid.iter().all(|&v| v) {
            Verdict::Valid
        } else {
            notes.push("a superblock copy fails; another is loaded".into());
            Verdict::Recoverable
        };
        Report {
            family: fam,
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
            "superblock:*" => (0..self.layout.superblocks.len())
                .map(|i| i.to_string())
                .collect(),
            "entry:*" => self
                .loaded(data)
                .and_then(|sb| self.dir(data, sb))
                .unwrap_or_default()
                .into_iter()
                .map(|e| e.name)
                .collect(),
            _ => vec![],
        }
    }

    fn resolve(&self, data: &[u8], region: &str) -> Result<Region> {
        if region == "image" {
            return Ok(Region::single(0, data.len()));
        }
        if let Some(i) = region.strip_prefix("superblock:") {
            let i: usize = i.parse().map_err(|_| region_err(region))?;
            let sb = *self
                .layout
                .superblocks
                .get(i)
                .ok_or_else(|| region_err(region))?;
            return Ok(Region::single(sb, self.layout.superblock_bytes));
        }
        if let Some(name) = region.strip_prefix("entry:") {
            let e = self.entry(data, name)?;
            return Ok(Region::single(e.at, ENTRY));
        }
        if let Some(name) = region.strip_prefix("file:") {
            let e = self.entry(data, name)?;
            bytes_at(data, e.data, e.used)?;
            return Ok(Region::single(e.data, e.used));
        }
        Err(region_err(region))
    }

    fn fix(&self, data: &mut [u8]) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for (i, &sb) in self.layout.superblocks.iter().enumerate() {
            let Some(dir) = self.dir(data, sb) else {
                continue;
            };
            for e in dir.iter().filter(|e| e.used > 0) {
                if let Some(s) = self.file_site(data, e) {
                    if s.write(data)? {
                        out.push(format!("superblock{i}/{}: crc", e.name));
                    }
                }
            }
            if self.sb_site(sb).write(data)? {
                out.push(format!("superblock{i}: crc"));
            }
        }
        Ok(out)
    }

    fn rewrite(&self, data: &[u8]) -> Result<Vec<u8>> {
        let l = &self.layout;
        struct Ent {
            at: usize,
            name: [u8; NAME],
            words: [u32; 4],
        }
        struct Sb {
            at: usize,
            magic: Vec<u8>,
            crc: u32,
            count: u32,
            entries: Vec<Ent>,
        }
        let mut sbs = Vec::new();
        let mut claimed = Vec::new();
        for &sb in &l.superblocks {
            let Some(dir) = self.dir(data, sb) else {
                continue;
            };
            let mut entries = Vec::new();
            for e in &dir {
                let mut name = [0u8; NAME];
                name.copy_from_slice(&data[e.at..e.at + NAME]);
                entries.push(Ent {
                    at: e.at,
                    name,
                    words: [
                        u32_at(data, e.at + 16)?,
                        u32_at(data, e.at + 20)?,
                        u32_at(data, e.at + 24)?,
                        u32_at(data, e.at + 28)?,
                    ],
                });
            }
            claimed.push(sb..sb + ENTRIES + dir.len() * ENTRY);
            sbs.push(Sb {
                at: sb,
                magic: data[sb..sb + 4].to_vec(),
                crc: u32_at(data, sb + CRC)?,
                count: u32_at(data, sb + COUNT)?,
                entries,
            });
        }
        let gaps = Gaps::capture(data, &mut claimed);
        let mut out = vec![0u8; data.len()];
        gaps.emit(&mut out);
        for s in &sbs {
            super::put(&mut out, s.at, &s.magic);
            super::put(&mut out, s.at + CRC, &s.crc.to_le_bytes());
            super::put(&mut out, s.at + COUNT, &s.count.to_le_bytes());
            for e in &s.entries {
                super::put(&mut out, e.at, &e.name);
                for (k, w) in e.words.iter().enumerate() {
                    super::put(&mut out, e.at + 16 + 4 * k, &w.to_le_bytes());
                }
            }
        }
        Ok(out)
    }

    /// Every file of the loaded directory with data (`file:<name>`).
    fn contents(&self, data: &[u8]) -> Vec<(String, Vec<u8>)> {
        let Some(sb) = self.loaded(data) else {
            return vec![];
        };
        self.dir(data, sb)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| e.used > 0)
            .filter_map(|e| {
                Some((
                    format!("file:{}", e.name),
                    data.get(e.data..e.data.checked_add(e.used)?)?.to_vec(),
                ))
            })
            .collect()
    }
}
