//! Nintendo DS backup-memory saves.
//!
//! A DS cartridge save is a raw image of the card's backup device (EEPROM, FLASH or
//! FRAM). The device protocol is fixed by the platform; the layout inside is each
//! program's own. This crate models that layout in two parts:
//!
//! - **Container families** ([`family`]): the structural schemes programs use to store
//!   records with integrity checks and redundancy — a block journal with generation
//!   markers, fixed slot records, A/B copy records, chained CRC blocks, and a small
//!   directory file system on FLASH. A family codec knows how to find the units, verify
//!   every check, rebuild them, and recompute checksums. It knows nothing of any one
//!   program.
//! - **Field maps** ([`map::FieldMap`]): data files that select a family, give its layout
//!   parameters and list typed fields ([`FieldDef`]) with their meaning and the evidence
//!   for them. Maps describe particular programs, so they are not part of this crate;
//!   they are loaded at run time.
//!
//! - **Definitions** ([`def::SaveDef`], `ndskit.save-def/1`): the generic engine. A
//!   definition carries the cross-kit save-constraint document (media and wrong-size /
//!   wrong-media guards, slots and mirrors, checksums by algorithm and covered range,
//!   typed fields with value rules, certainty and evidence) plus kit extensions (exact
//!   checksum parameters, an optional container field map). One engine checks, reads,
//!   writes, fixes and synthesizes every definition; [`def::migrate_map`] turns a field
//!   map into one.
//!
//! Every family implements [`SaveFormat`]: `detect`, `verify` → [`Report`], `fields`,
//! `get`/`set` of typed [`Value`]s by [`FieldId`], `fix`, and `rewrite` (parse into the
//! family's model and write it back unchanged, byte for byte).
//!
//! Checksums are explicit [`checksum::Site`]s — algorithm, stored-field location and
//! covered range — built on `formatkit_core::checksum`.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(all(test, not(feature = "std")))]
extern crate std;

/// `alloc` names the `std` prelude would otherwise provide.
#[allow(unused_imports)]
mod prelude {
    pub(crate) use alloc::borrow::ToOwned;
    pub(crate) use alloc::boxed::Box;
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
}
#[allow(unused_imports)]
use prelude::*;

pub mod catalog;
pub mod checksum;
pub mod def;
pub mod def_ext;
pub mod family;
pub mod field;
pub mod map;
pub mod report;

pub use def::SaveDef;
pub use field::{FieldDef, FieldId, FieldType, Loc, Region, Span, Value};

/// Parse an unsigned integer in decimal or `0x` hex (command-line field values).
pub fn field_uint(s: &str) -> formatkit_core::Result<u64> {
    field::parse_uint(s)
}
pub use map::FieldMap;
pub use report::{Check, CheckKind, Report, Unit, UnitState, Verdict};

use formatkit_core::{Error, Result};
use serde_json::{json, Value as Json};

/// The container families this crate implements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    BlockJournal,
    SlotRecords,
    CopyPairRecords,
    CrcChainedBlocks,
    FlashDirectory,
}

impl Family {
    pub const ALL: [Family; 5] = [
        Self::BlockJournal,
        Self::SlotRecords,
        Self::CopyPairRecords,
        Self::CrcChainedBlocks,
        Self::FlashDirectory,
    ];

    /// The name used in field maps and corpus keys.
    pub fn name(self) -> &'static str {
        match self {
            Self::BlockJournal => "block-journal",
            Self::SlotRecords => "slot-records",
            Self::CopyPairRecords => "copy-pair-records",
            Self::CrcChainedBlocks => "crc-chained-blocks",
            Self::FlashDirectory => "flash-directory",
        }
    }

    pub fn from_name(s: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|f| f.name() == s)
            .ok_or_else(|| Error::Malformed(format!("unknown save family {s:?}")))
    }
}

/// How well a layout matches an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    /// The image has the map's device size and carries this layout's signatures.
    pub matched: bool,
    /// Passing signature and checksum checks; higher is stronger.
    pub score: u32,
    pub evidence: Vec<String>,
}

impl Detection {
    pub(crate) fn from_report(r: &Report, size_ok: bool) -> Self {
        let mut score = 0;
        let mut evidence = Vec::new();
        for (u, c) in r.checks() {
            if c.ok && !matches!(u.state, UnitState::Erased | UnitState::Empty) {
                score += 1;
                if evidence.len() < 8 {
                    evidence.push(format!("{}: {} ok", u.name, c.name));
                }
            }
        }
        if !size_ok {
            evidence.push("image size differs from the map's device size".into());
        }
        Self {
            matched: size_ok && r.verdict != Verdict::Unrecognised && score > 0,
            score,
            evidence,
        }
    }
}

/// How one field is guarded, for reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldStatus {
    pub id: FieldId,
    /// Absolute offset.
    pub at: usize,
    pub value: Value,
    /// Checksums that cover the field's bytes: a change needs `fix`.
    pub checksums: Vec<String>,
    /// The value rule the reader enforces, or `None` for "unchecked" (the reader takes
    /// any value once checksums are fixed).
    pub rule: Option<String>,
}

impl FieldStatus {
    pub fn to_json(&self) -> Json {
        json!({
            "id": self.id.to_string(),
            "at": self.at,
            "value": self.value.to_json(),
            "checksums": self.checksums,
            "rule": self.rule.clone().unwrap_or_else(|| "unchecked".into()),
        })
    }
}

/// A save layout: one family codec with its parameters and field map.
pub trait SaveFormat {
    fn family(&self) -> Family;

    /// Whether `data` carries this layout.
    fn detect(&self, data: &[u8]) -> Detection;

    /// Evaluate every check the reader applies, unit by unit.
    fn verify(&self, data: &[u8]) -> Report;

    /// The family's own structural fields followed by the map's fields.
    fn fields(&self) -> &[FieldDef];

    /// The instances of an instanced region pattern (`slot:*` → `0`, `1`, ...) present
    /// in `data`. A pattern without `*` has no instances.
    fn instances(&self, data: &[u8], pattern: &str) -> Vec<String>;

    /// Resolve a concrete region name against `data`.
    fn resolve(&self, data: &[u8], region: &str) -> Result<Region>;

    /// Recompute every checksum of every unit in use. Returns the checks it rewrote.
    fn fix(&self, data: &mut [u8]) -> Result<Vec<String>>;

    /// Parse `data` into the family's model and write it back unchanged.
    fn rewrite(&self, data: &[u8]) -> Result<Vec<u8>>;

    /// Decoded content of every loaded logical unit by region name (`file:0`, `slot:1`,
    /// `copy:A/name`, `block:3`, ...).
    fn contents(&self, data: &[u8]) -> Vec<(String, Vec<u8>)>;

    /// Called before a field write into `region`; a family whose unused units read as
    /// zero-filled materialises the unit here.
    fn prepare(&self, _data: &mut [u8], _region: &str) -> Result<()> {
        Ok(())
    }

    fn field(&self, path: &str) -> Option<&FieldDef> {
        self.fields().iter().find(|f| f.path == path)
    }

    /// Every field instance present in `data`.
    fn field_ids(&self, data: &[u8]) -> Vec<FieldId> {
        let mut out = Vec::new();
        for f in self.fields() {
            if f.is_instanced() {
                for i in self.instances(data, &f.region) {
                    out.push(FieldId::new(&f.path, Some(&i)));
                }
            } else {
                out.push(FieldId::new(&f.path, None));
            }
        }
        out
    }

    /// The field definition and the concrete region name for `id`.
    fn target(&self, data: &[u8], id: &FieldId) -> Result<(&FieldDef, String)> {
        let f = self
            .field(&id.path)
            .ok_or_else(|| Error::Malformed(format!("no field {:?}", id.path)))?;
        let region = match (&id.instance, f.is_instanced()) {
            (Some(i), true) => {
                if !self.instances(data, &f.region).contains(i) {
                    return Err(Error::Malformed(format!(
                        "{id}: no instance {i:?} of {} in this save",
                        f.region
                    )));
                }
                f.region.replacen('*', i, 1)
            }
            (None, false) => f.region.clone(),
            (None, true) => {
                return Err(Error::Malformed(format!(
                    "{} is instanced; name one of {:?}",
                    id.path,
                    self.instances(data, &f.region)
                )))
            }
            (Some(_), false) => {
                return Err(Error::Malformed(format!("{} is not instanced", id.path)))
            }
        };
        Ok((f, region))
    }

    /// Absolute offset of the field `id`.
    fn locate(&self, data: &[u8], id: &FieldId) -> Result<usize> {
        let (f, region) = self.target(data, id)?;
        self.resolve(data, &region)?
            .locate(f.loc.offset(), f.loc.len(f.ty))
    }

    fn get(&self, data: &[u8], id: &FieldId) -> Result<Value> {
        let (f, _) = self.target(data, id)?;
        field::decode(data, self.locate(data, id)?, f.loc, f.ty)
    }

    /// Write a field. Checksums are not touched; call [`SaveFormat::fix`] afterwards.
    fn set(&self, data: &mut [u8], id: &FieldId, value: &Value) -> Result<()> {
        let (f, region) = self.target(data, id)?;
        let (loc, ty) = (f.loc, f.ty);
        self.prepare(data, &region)?;
        let abs = self.locate(data, id)?;
        field::encode(data, abs, loc, ty, value)
    }

    /// Value, covering checksums and value rule of every field instance.
    fn field_status(&self, data: &[u8], report: &Report) -> Vec<FieldStatus> {
        let mut out = Vec::new();
        for id in self.field_ids(data) {
            let Ok((f, _)) = self.target(data, &id) else {
                continue;
            };
            let (Ok(at), Ok(value)) = (self.locate(data, &id), self.get(data, &id)) else {
                continue;
            };
            let len = f.loc.len(f.ty);
            out.push(FieldStatus {
                checksums: report.checksums_over(at..at + len),
                rule: f.rule.clone(),
                id,
                at,
                value,
            });
        }
        out
    }
}

/// Backup device classes whose image size is `size` bytes (the `CARDBackupType` device
/// classes of NitroSDK `include/nitro/card/backup.h`: device, size and vendor bits). Save files are raw images of
/// the whole device, so the size alone narrows the class.
pub fn device_classes(size: usize) -> &'static [&'static str] {
    const KIB: usize = 1024;
    const MIB: usize = 1024 * KIB;
    const CLASSES: &[(usize, &str)] = &[
        (512, "EEPROM 4 Kbit"),
        (8 * KIB, "EEPROM 64 Kbit"),
        (32 * KIB, "FRAM 256 Kbit"),
        (64 * KIB, "EEPROM 512 Kbit"),
        (256 * KIB, "FLASH 2 Mbit"),
        (512 * KIB, "FLASH 4 Mbit"),
        (MIB, "FLASH 8 Mbit"),
        (2 * MIB, "FLASH 16 Mbit"),
        (8 * MIB, "FLASH 64 Mbit"),
    ];
    CLASSES
        .iter()
        .position(|&(n, _)| n == size)
        .map_or(&[], |i| core::slice::from_ref(&CLASSES[i].1))
}

/// Open a save layout from a field map.
pub fn open(map: &FieldMap) -> Result<Box<dyn SaveFormat>> {
    family::open(map)
}

/// Shared range helpers.
pub(crate) fn region_err(region: &str) -> Error {
    Error::Malformed(format!("unknown region {region:?}"))
}
