//! Slot records: `slots` independent records of `record_bytes` at a fixed `stride`, each
//! with its own signature(s) and checksum. There is no redundancy; a record whose
//! signature is absent is an empty slot, and a record whose checksum fails is rejected
//! (programs typically show it as empty too).
//!
//! Layout parameters:
//! `{"slots", "stride", "record_bytes", "base"?: 0,
//!   "signatures": [{"name"?, "offset", "ascii"|"hex"}],
//!   "checksum": {"algorithm", "init"?, "field": off, "covers": [start, end]}}`
//! (offsets relative to the record).
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};
use serde_json::Value as Json;

use super::{algorithm, req, Gaps, Signature};
use crate::checksum::{Algorithm, Site};
use crate::field::{json_usize, FieldDef, FieldType, Region};
use crate::report::{Check, CheckKind, Report, Unit, UnitState, Verdict};
use crate::{region_err, Detection, Family, SaveFormat};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotLayout {
    pub base: usize,
    pub slots: usize,
    pub stride: usize,
    pub record_bytes: usize,
    pub signatures: Vec<Signature>,
    pub algorithm: Algorithm,
    pub field: usize,
    pub covers: (usize, usize),
}

impl SlotLayout {
    pub fn from_json(v: &Json) -> Result<Self> {
        let c = v
            .get("checksum")
            .ok_or_else(|| Error::Malformed("layout: missing checksum".into()))?;
        let covers = super::req_arr(c, "covers")?;
        let cov = |i: usize| {
            json_usize(covers.get(i))
                .ok_or_else(|| Error::Malformed("layout: bad checksum covers".into()))
        };
        let mut signatures = Vec::new();
        for (i, s) in super::req_arr(v, "signatures")?.iter().enumerate() {
            signatures.push(Signature::from_json(s, &format!("magic{i}"))?);
        }
        let l = Self {
            base: json_usize(v.get("base")).unwrap_or(0),
            slots: req(v, "slots")?,
            stride: req(v, "stride")?,
            record_bytes: req(v, "record_bytes")?,
            signatures,
            algorithm: algorithm(c)?,
            field: req(c, "field")?,
            covers: (cov(0)?, cov(1)?),
        };
        let fits = |o: usize, n: usize| o.checked_add(n).is_some_and(|e| e <= l.record_bytes);
        if l.slots == 0
            || l.signatures.is_empty()
            || l.record_bytes > l.stride
            || !fits(l.field, l.algorithm.width())
            || l.covers.0 > l.covers.1
            || l.covers.1 > l.record_bytes
            || !l.signatures.iter().all(|s| fits(s.offset, s.bytes.len()))
        {
            return Err(Error::Malformed(
                "layout: slot geometry is inconsistent".into(),
            ));
        }
        Ok(l)
    }

    fn at(&self, n: usize) -> usize {
        self.base + n * self.stride
    }

    fn end(&self) -> usize {
        self.at(self.slots - 1) + self.record_bytes
    }
}

pub struct SlotRecords {
    layout: SlotLayout,
    device: Option<usize>,
    fields: Vec<FieldDef>,
}

impl SlotRecords {
    pub fn new(layout: SlotLayout, device: Option<usize>, map: Vec<FieldDef>) -> Result<Self> {
        let mut fields: Vec<FieldDef> = layout
            .signatures
            .iter()
            .map(|s| {
                FieldDef::new(
                    &format!("record.{}", s.name),
                    "slot:*",
                    s.offset,
                    FieldType::Bytes(s.bytes.len()),
                )
                .rule(&format!("== {}", crate::field::hex(&s.bytes)))
            })
            .collect();
        let ty = if layout.algorithm.width() == 2 {
            FieldType::U16
        } else {
            FieldType::U32
        };
        fields.push(
            FieldDef::new("record.checksum", "slot:*", layout.field, ty).rule(&format!(
                "{} over record bytes 0x{:x}..0x{:x}",
                layout.algorithm.label(),
                layout.covers.0,
                layout.covers.1
            )),
        );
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

    fn site(&self, n: usize) -> Site {
        let at = self.layout.at(n);
        Site::new(
            self.layout.algorithm,
            at + self.layout.field,
            at + self.layout.covers.0..at + self.layout.covers.1,
        )
    }

    fn signed(&self, data: &[u8], n: usize) -> bool {
        let at = self.layout.at(n);
        self.layout.signatures.iter().all(|s| s.matches(data, at))
    }

    fn present(&self, data: &[u8], n: usize) -> bool {
        let at = self.layout.at(n);
        self.layout.signatures.iter().any(|s| s.matches(data, at))
    }
}

impl SaveFormat for SlotRecords {
    fn family(&self) -> Family {
        Family::SlotRecords
    }

    fn detect(&self, data: &[u8]) -> Detection {
        let size_ok = self.device.is_none_or(|d| d == data.len());
        Detection::from_report(&self.verify(data), size_ok)
    }

    fn verify(&self, data: &[u8]) -> Report {
        let l = &self.layout;
        if data.len() < l.end() {
            return Report {
                family: Family::SlotRecords.name(),
                verdict: Verdict::Unrecognised,
                units: vec![],
                notes: vec![format!("image is smaller than {} slots", l.slots)],
            };
        }
        let mut units = Vec::new();
        for n in 0..l.slots {
            let at = l.at(n);
            let name = format!("slot{n}");
            let mut checks: Vec<Check> = l
                .signatures
                .iter()
                .map(|s| Check::bytes(&s.name, CheckKind::Magic, at + s.offset, data, &s.bytes))
                .collect();
            let present = self.present(data, n);
            if present {
                checks.push(Check::checksum("checksum", &self.site(n), data));
            }
            let mut u = Unit::new(&name, at..at + l.record_bytes, checks);
            if !present {
                u.state = if data[at..at + l.record_bytes].iter().all(|&b| b == 0xFF) {
                    UnitState::Erased
                } else {
                    UnitState::Empty
                };
                u.selected = false;
            }
            units.push(u);
        }
        let mut notes = Vec::new();
        let verdict = if units.iter().any(|u| u.state == UnitState::Invalid) {
            Verdict::Invalid
        } else if units.iter().all(|u| u.state != UnitState::Valid) {
            notes.push("no slot holds a record".into());
            Verdict::Unrecognised
        } else {
            Verdict::Valid
        };
        Report {
            family: Family::SlotRecords.name(),
            verdict,
            units,
            notes,
        }
    }

    fn fields(&self) -> &[FieldDef] {
        &self.fields
    }

    fn instances(&self, data: &[u8], pattern: &str) -> Vec<String> {
        if pattern != "slot:*" || data.len() < self.layout.end() {
            return vec![];
        }
        (0..self.layout.slots)
            .filter(|&n| self.present(data, n))
            .map(|n| n.to_string())
            .collect()
    }

    fn resolve(&self, data: &[u8], region: &str) -> Result<Region> {
        if region == "image" {
            return Ok(Region::single(0, data.len()));
        }
        let n: usize = region
            .strip_prefix("slot:")
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| region_err(region))?;
        if n >= self.layout.slots {
            return Err(region_err(region));
        }
        Ok(Region::single(self.layout.at(n), self.layout.record_bytes))
    }

    fn fix(&self, data: &mut [u8]) -> Result<Vec<String>> {
        let mut out = Vec::new();
        if data.len() < self.layout.end() {
            return Err(Error::Truncated {
                offset: 0,
                needed: self.layout.end(),
                available: data.len(),
            });
        }
        for n in 0..self.layout.slots {
            if self.signed(data, n) && self.site(n).write(data)? {
                out.push(format!("slot{n}: checksum"));
            }
        }
        Ok(out)
    }

    fn rewrite(&self, data: &[u8]) -> Result<Vec<u8>> {
        let l = &self.layout;
        if data.len() < l.end() {
            return Err(Error::Truncated {
                offset: 0,
                needed: l.end(),
                available: data.len(),
            });
        }
        // Model: each record split into signatures, checksum and body; padding kept.
        struct Rec {
            at: usize,
            sigs: Vec<(usize, Vec<u8>)>,
            checksum: Vec<u8>,
            body: Gaps,
        }
        let mut recs = Vec::new();
        let mut claimed = Vec::new();
        for n in 0..l.slots {
            let at = l.at(n);
            let rec = &data[at..at + l.record_bytes];
            let mut own: Vec<_> = l
                .signatures
                .iter()
                .map(|s| s.offset..s.offset + s.bytes.len())
                .collect();
            own.push(l.field..l.field + l.algorithm.width());
            if super::overlaps(&own) {
                return Err(Error::Malformed(
                    "layout: signature overlaps checksum".into(),
                ));
            }
            recs.push(Rec {
                at,
                sigs: l
                    .signatures
                    .iter()
                    .map(|s| (s.offset, rec[s.offset..s.offset + s.bytes.len()].to_vec()))
                    .collect(),
                checksum: rec[l.field..l.field + l.algorithm.width()].to_vec(),
                body: Gaps::capture(rec, &mut own),
            });
            claimed.push(at..at + l.record_bytes);
        }
        let outside = Gaps::capture(data, &mut claimed);
        let mut out = vec![0u8; data.len()];
        outside.emit(&mut out);
        for r in &recs {
            let rec = &mut out[r.at..r.at + l.record_bytes];
            r.body.emit(rec);
            for (o, b) in &r.sigs {
                super::put(rec, *o, b);
            }
            super::put(rec, l.field, &r.checksum);
        }
        Ok(out)
    }

    fn contents(&self, data: &[u8]) -> Vec<(String, Vec<u8>)> {
        self.instances(data, "slot:*")
            .into_iter()
            .filter_map(|i| {
                let n: usize = i.parse().ok()?;
                let at = self.layout.at(n);
                Some((
                    format!("slot:{n}"),
                    data.get(at..at + self.layout.record_bytes)?.to_vec(),
                ))
            })
            .collect()
    }
}
