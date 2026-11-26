//! Copy-pair records: a signature, then two (or more) full copies of the same set of
//! named records. Each record is `{u32 used, u32 sum, payload[n]}` with
//! `sum = 1 + Σ payload` (wrapping `u32`).
//!
//! - `used == 0`: the record is empty. The reader treats its payload as zero-filled and
//!   does not check the sum. Writing a field into an empty record materialises it
//!   (zero payload, `used = 1`), which reads the same.
//! - The reader takes the first copy unless that copy's record fails its sum; then it
//!   takes the next copy whose record passes (and normally rewrites the first). An empty
//!   first copy is a valid answer: later copies are ignored.
//!
//! Layout parameters:
//! `{"signature": {"offset", "ascii"|"hex"},
//!   "copies": [{"name": "A", "offset"}, ...], "copy_bytes",
//!   "records": [{"name", "offset", "payload"}]}`
//! (record offsets relative to their copy).
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{u32_at, Error, Result};
use serde_json::Value as Json;

use super::{req, req_arr, Gaps, Signature};
use crate::checksum::{Algorithm, Site};
use crate::field::{FieldDef, FieldType, Region};
use crate::report::{Check, CheckKind, Report, Unit, UnitState, Verdict};
use crate::{region_err, Detection, Family, SaveFormat};

const USED: usize = 0;
const SUM: usize = 4;
const PAYLOAD: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordDef {
    pub name: String,
    pub offset: usize,
    pub payload: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyPairLayout {
    pub signature: Signature,
    pub copies: Vec<(String, usize)>,
    pub copy_bytes: usize,
    pub records: Vec<RecordDef>,
}

impl CopyPairLayout {
    pub fn from_json(v: &Json) -> Result<Self> {
        let name = |x: &Json| -> Result<String> {
            x.get("name")
                .and_then(Json::as_str)
                .map(str::to_string)
                .ok_or_else(|| Error::Malformed("layout: unnamed copy or record".into()))
        };
        let mut copies = Vec::new();
        for c in req_arr(v, "copies")? {
            copies.push((name(c)?, req(c, "offset")?));
        }
        let mut records = Vec::new();
        for r in req_arr(v, "records")? {
            records.push(RecordDef {
                name: name(r)?,
                offset: req(r, "offset")?,
                payload: req(r, "payload")?,
            });
        }
        let l = Self {
            signature: Signature::from_json(
                v.get("signature")
                    .ok_or_else(|| Error::Malformed("layout: missing signature".into()))?,
                "signature",
            )?,
            copies,
            copy_bytes: req(v, "copy_bytes")?,
            records,
        };
        let spans: Vec<_> = l
            .records
            .iter()
            .map(|r| r.offset..r.offset + PAYLOAD + r.payload)
            .collect();
        let mut copy_spans: Vec<_> = l.copies.iter().map(|c| c.1..c.1 + l.copy_bytes).collect();
        copy_spans.push(l.signature.offset..l.signature.offset + l.signature.bytes.len());
        if l.copies.len() < 2
            || l.records.is_empty()
            || spans.iter().any(|s| s.end > l.copy_bytes)
            || super::overlaps(&spans)
            || super::overlaps(&copy_spans)
        {
            return Err(Error::Malformed(
                "layout: copy geometry is inconsistent".into(),
            ));
        }
        Ok(l)
    }

    fn end(&self) -> usize {
        self.copies
            .iter()
            .map(|c| c.1 + self.copy_bytes)
            .chain([self.signature.offset + self.signature.bytes.len()])
            .max()
            .unwrap_or(0)
    }

    fn record_at(&self, copy: usize, rec: usize) -> usize {
        self.copies[copy].1 + self.records[rec].offset
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecState {
    Empty,
    Valid,
    Bad,
}

pub struct CopyPairRecords {
    layout: CopyPairLayout,
    device: Option<usize>,
    fields: Vec<FieldDef>,
}

impl CopyPairRecords {
    pub fn new(layout: CopyPairLayout, device: Option<usize>, map: Vec<FieldDef>) -> Result<Self> {
        let mut fields = vec![FieldDef::new(
            "signature",
            "image",
            layout.signature.offset,
            FieldType::Bytes(layout.signature.bytes.len()),
        )
        .rule(&format!(
            "== {}",
            crate::field::hex(&layout.signature.bytes)
        ))];
        for r in &layout.records {
            let head = format!("copy:*/{}/head", r.name);
            fields.push(
                FieldDef::new(&format!("{}.used", r.name), &head, USED, FieldType::U32)
                    .rule("0 = empty: payload reads as zero, sum unchecked"),
            );
            fields.push(
                FieldDef::new(&format!("{}.sum", r.name), &head, SUM, FieldType::U32)
                    .rule("1 + sum of payload bytes"),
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

    fn site(&self, copy: usize, rec: usize) -> Site {
        let at = self.layout.record_at(copy, rec);
        let n = self.layout.records[rec].payload;
        Site::new(
            Algorithm::OnePlusSum8,
            at + SUM,
            at + PAYLOAD..at + PAYLOAD + n,
        )
    }

    fn state(&self, data: &[u8], copy: usize, rec: usize) -> RecState {
        let at = self.layout.record_at(copy, rec);
        match u32_at(data, at + USED) {
            Ok(0) => RecState::Empty,
            Ok(_) if self.site(copy, rec).verify(data).unwrap_or(false) => RecState::Valid,
            _ => RecState::Bad,
        }
    }

    /// The copy the reader loads for `rec`, if any.
    fn pick(&self, data: &[u8], rec: usize) -> Option<usize> {
        match self.state(data, 0, rec) {
            RecState::Empty | RecState::Valid => Some(0),
            RecState::Bad => {
                (1..self.layout.copies.len()).find(|&c| self.state(data, c, rec) == RecState::Valid)
            }
        }
    }

    fn copy_index(&self, name: &str) -> Option<usize> {
        self.layout.copies.iter().position(|c| c.0 == name)
    }

    fn rec_index(&self, name: &str) -> Option<usize> {
        self.layout.records.iter().position(|r| r.name == name)
    }

    /// `copy:<c>/<record>` or `copy:<c>/<record>/head`.
    fn parse_region(&self, region: &str) -> Option<(usize, usize, bool)> {
        let rest = region.strip_prefix("copy:")?;
        let (c, rest) = rest.split_once('/')?;
        let (r, head) = match rest.strip_suffix("/head") {
            Some(r) => (r, true),
            None => (rest, false),
        };
        Some((self.copy_index(c)?, self.rec_index(r)?, head))
    }
}

impl SaveFormat for CopyPairRecords {
    fn family(&self) -> Family {
        Family::CopyPairRecords
    }

    fn detect(&self, data: &[u8]) -> Detection {
        let size_ok = self.device.is_none_or(|d| d == data.len());
        Detection::from_report(&self.verify(data), size_ok)
    }

    fn verify(&self, data: &[u8]) -> Report {
        let l = &self.layout;
        let fam = Family::CopyPairRecords.name();
        if data.len() < l.end() {
            return Report {
                family: fam,
                verdict: Verdict::Unrecognised,
                units: vec![],
                notes: vec![format!("image is smaller than {} bytes", l.end())],
            };
        }
        let sig = Check::bytes(
            "signature",
            CheckKind::Magic,
            l.signature.offset,
            data,
            &l.signature.bytes,
        );
        let sig_ok = sig.ok;
        let mut units = vec![Unit::new(
            "signature",
            l.signature.offset..l.signature.offset + l.signature.bytes.len(),
            vec![sig],
        )];
        let mut notes = Vec::new();
        let mut verdict = if sig_ok {
            Verdict::Valid
        } else {
            notes.push("signature absent".into());
            Verdict::Unrecognised
        };
        for (ri, r) in l.records.iter().enumerate() {
            let picked = self.pick(data, ri);
            for (ci, (cname, _)) in l.copies.iter().enumerate() {
                let at = l.record_at(ci, ri);
                let used = u32_at(data, at + USED).unwrap_or(0);
                let mut checks = vec![Check::value(
                    "used",
                    CheckKind::Structure,
                    at + USED,
                    4,
                    format!("{used}"),
                    "any (0 = empty)".into(),
                    true,
                )];
                // An empty record's sum is not checked by the reader.
                if used != 0 {
                    checks.push(Check::checksum("sum", &self.site(ci, ri), data));
                }
                let mut u = Unit::new(
                    &format!("{cname}.{}", r.name),
                    at..at + PAYLOAD + r.payload,
                    checks,
                );
                if used == 0 {
                    u.state = UnitState::Empty;
                }
                u.selected = picked == Some(ci);
                units.push(u);
            }
            if sig_ok {
                match picked {
                    Some(0) => {}
                    Some(c) => {
                        notes.push(format!(
                            "{}: copy {} fails, copy {} is loaded",
                            r.name, l.copies[0].0, l.copies[c].0
                        ));
                        if verdict == Verdict::Valid {
                            verdict = Verdict::Recoverable;
                        }
                    }
                    None => {
                        notes.push(format!("{}: no copy passes", r.name));
                        verdict = Verdict::Invalid;
                    }
                }
            }
        }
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

    fn instances(&self, _data: &[u8], pattern: &str) -> Vec<String> {
        if pattern.starts_with("copy:*/") {
            self.layout.copies.iter().map(|c| c.0.clone()).collect()
        } else {
            vec![]
        }
    }

    fn resolve(&self, data: &[u8], region: &str) -> Result<Region> {
        if region == "image" {
            return Ok(Region::single(0, data.len()));
        }
        let (c, r, head) = self
            .parse_region(region)
            .ok_or_else(|| region_err(region))?;
        let at = self.layout.record_at(c, r);
        Ok(if head {
            Region::single(at, PAYLOAD)
        } else {
            Region::single(at + PAYLOAD, self.layout.records[r].payload)
        })
    }

    fn prepare(&self, data: &mut [u8], region: &str) -> Result<()> {
        let Some((c, r, head)) = self.parse_region(region) else {
            return Ok(());
        };
        if head {
            return Ok(());
        }
        let at = self.layout.record_at(c, r);
        if u32_at(data, at + USED)? == 0 {
            let n = self.layout.records[r].payload;
            formatkit_core::bytes_at_mut(data, at + PAYLOAD, n)?.fill(0);
            formatkit_core::write_uint_le_at::<4>(data, at + USED, 1)?;
        }
        Ok(())
    }

    fn fix(&self, data: &mut [u8]) -> Result<Vec<String>> {
        let l = &self.layout;
        if data.len() < l.end() {
            return Err(Error::Truncated {
                offset: 0,
                needed: l.end(),
                available: data.len(),
            });
        }
        let mut out = Vec::new();
        for ci in 0..l.copies.len() {
            for ri in 0..l.records.len() {
                let at = l.record_at(ci, ri);
                if u32_at(data, at + USED)? != 0 && self.site(ci, ri).write(data)? {
                    out.push(format!("{}.{}: sum", l.copies[ci].0, l.records[ri].name));
                }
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
        struct Rec {
            at: usize,
            used: u32,
            sum: u32,
            payload: Vec<u8>,
        }
        let sig = data[l.signature.offset..l.signature.offset + l.signature.bytes.len()].to_vec();
        let mut recs = Vec::new();
        let mut claimed = Vec::new();
        claimed.push(l.signature.offset..l.signature.offset + sig.len());
        for ci in 0..l.copies.len() {
            for (ri, r) in l.records.iter().enumerate() {
                let at = l.record_at(ci, ri);
                recs.push(Rec {
                    at,
                    used: u32_at(data, at + USED)?,
                    sum: u32_at(data, at + SUM)?,
                    payload: data[at + PAYLOAD..at + PAYLOAD + r.payload].to_vec(),
                });
                claimed.push(at..at + PAYLOAD + r.payload);
            }
        }
        let gaps = Gaps::capture(data, &mut claimed);
        let mut out = vec![0u8; data.len()];
        gaps.emit(&mut out);
        super::put(&mut out, l.signature.offset, &sig);
        for r in &recs {
            super::put(&mut out, r.at + USED, &r.used.to_le_bytes());
            super::put(&mut out, r.at + SUM, &r.sum.to_le_bytes());
            super::put(&mut out, r.at + PAYLOAD, &r.payload);
        }
        Ok(out)
    }

    /// The payload the reader loads for each record (zero-filled when empty).
    fn contents(&self, data: &[u8]) -> Vec<(String, Vec<u8>)> {
        let l = &self.layout;
        if data.len() < l.end() {
            return vec![];
        }
        let mut out = Vec::new();
        for (ri, r) in l.records.iter().enumerate() {
            let Some(c) = self.pick(data, ri) else {
                continue;
            };
            let at = l.record_at(c, ri);
            let payload = if self.state(data, c, ri) == RecState::Empty {
                vec![0u8; r.payload]
            } else {
                data[at + PAYLOAD..at + PAYLOAD + r.payload].to_vec()
            };
            out.push((format!("copy:{}/{}", l.copies[c].0, r.name), payload));
        }
        out
    }
}
