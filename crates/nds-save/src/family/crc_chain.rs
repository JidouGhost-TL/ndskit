//! CRC-chained blocks: one image framed by signatures, with a chain of blocks between
//! them, each `{u16 crc, data[len]}` where `crc` is a CRC over the block's data. Block
//! data is often a bit-packed stream; fields address it as bytes or bit ranges. There is
//! no redundancy: any failing block rejects the image.
//!
//! Layout parameters:
//! `{"signatures": [{"name"?, "offset", "ascii"|"hex"}],
//!   "checksum": {"algorithm": "crc16-ccitt", "init"},
//!   "blocks": [{"crc_at", "len"}, ...]}`
//! (absolute offsets; a block's data follows its CRC).
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};
use serde_json::Value as Json;

use super::{algorithm, req, req_arr, Gaps, Signature};
use crate::checksum::{Algorithm, Site};
use crate::field::{FieldDef, FieldType, Region};
use crate::report::{Check, CheckKind, Report, Unit, UnitState, Verdict};
use crate::{region_err, Detection, Family, SaveFormat};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrcChainLayout {
    pub signatures: Vec<Signature>,
    pub algorithm: Algorithm,
    /// `(crc offset, data length)`.
    pub blocks: Vec<(usize, usize)>,
}

impl CrcChainLayout {
    pub fn from_json(v: &Json) -> Result<Self> {
        let mut signatures = Vec::new();
        for (i, s) in req_arr(v, "signatures")?.iter().enumerate() {
            signatures.push(Signature::from_json(s, &format!("magic{i}"))?);
        }
        let mut blocks = Vec::new();
        for b in req_arr(v, "blocks")? {
            blocks.push((req(b, "crc_at")?, req(b, "len")?));
        }
        let l = Self {
            signatures,
            algorithm: algorithm(
                v.get("checksum")
                    .ok_or_else(|| Error::Malformed("layout: missing checksum".into()))?,
            )?,
            blocks,
        };
        let w = l.algorithm.width();
        let mut spans: Vec<_> = l
            .signatures
            .iter()
            .map(|s| s.offset..s.offset + s.bytes.len())
            .collect();
        spans.extend(l.blocks.iter().map(|&(c, n)| c..c + w + n));
        if l.blocks.is_empty() || super::overlaps(&spans) {
            return Err(Error::Malformed(
                "layout: block chain overlaps itself".into(),
            ));
        }
        Ok(l)
    }

    fn end(&self) -> usize {
        let w = self.algorithm.width();
        self.signatures
            .iter()
            .map(|s| s.offset + s.bytes.len())
            .chain(self.blocks.iter().map(|&(c, n)| c + w + n))
            .max()
            .unwrap_or(0)
    }
}

pub struct CrcChainedBlocks {
    layout: CrcChainLayout,
    device: Option<usize>,
    fields: Vec<FieldDef>,
}

impl CrcChainedBlocks {
    pub fn new(layout: CrcChainLayout, device: Option<usize>, map: Vec<FieldDef>) -> Result<Self> {
        let mut fields: Vec<FieldDef> = layout
            .signatures
            .iter()
            .map(|s| {
                FieldDef::new(&s.name, "image", s.offset, FieldType::Bytes(s.bytes.len()))
                    .rule(&format!("== {}", crate::field::hex(&s.bytes)))
            })
            .collect();
        let ty = if layout.algorithm.width() == 2 {
            FieldType::U16
        } else {
            FieldType::U32
        };
        fields.push(
            FieldDef::new("block.crc", "block:*/crc", 0, ty)
                .rule(&format!("{} of the block data", layout.algorithm.label())),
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

    fn site(&self, i: usize) -> Site {
        let (c, n) = self.layout.blocks[i];
        let w = self.layout.algorithm.width();
        Site::new(self.layout.algorithm, c, c + w..c + w + n)
    }
}

impl SaveFormat for CrcChainedBlocks {
    fn family(&self) -> Family {
        Family::CrcChainedBlocks
    }

    fn detect(&self, data: &[u8]) -> Detection {
        let size_ok = self.device.is_none_or(|d| d == data.len());
        Detection::from_report(&self.verify(data), size_ok)
    }

    fn verify(&self, data: &[u8]) -> Report {
        let l = &self.layout;
        let fam = Family::CrcChainedBlocks.name();
        if data.len() < l.end() {
            return Report {
                family: fam,
                verdict: Verdict::Unrecognised,
                units: vec![],
                notes: vec![format!("image is smaller than {} bytes", l.end())],
            };
        }
        let sigs: Vec<Check> = l
            .signatures
            .iter()
            .map(|s| Check::bytes(&s.name, CheckKind::Magic, s.offset, data, &s.bytes))
            .collect();
        let sig_ok = sigs.iter().all(|c| c.ok);
        let mut units = vec![Unit::new("signatures", 0..l.end(), sigs)];
        for i in 0..l.blocks.len() {
            let s = self.site(i);
            units.push(Unit::new(
                &format!("block{i}"),
                s.field..s.covers.end,
                vec![Check::checksum("crc", &s, data)],
            ));
        }
        let mut notes = Vec::new();
        let verdict = if !sig_ok && units[1..].iter().all(|u| u.state != UnitState::Valid) {
            notes.push("no signature and no passing block".into());
            Verdict::Unrecognised
        } else if units.iter().any(|u| u.state == UnitState::Invalid) {
            Verdict::Invalid
        } else {
            Verdict::Valid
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

    fn instances(&self, _data: &[u8], pattern: &str) -> Vec<String> {
        if pattern.starts_with("block:*") {
            (0..self.layout.blocks.len())
                .map(|i| i.to_string())
                .collect()
        } else {
            vec![]
        }
    }

    fn resolve(&self, data: &[u8], region: &str) -> Result<Region> {
        if region == "image" {
            return Ok(Region::single(0, data.len()));
        }
        let rest = region
            .strip_prefix("block:")
            .ok_or_else(|| region_err(region))?;
        let (i, crc) = match rest.strip_suffix("/crc") {
            Some(i) => (i, true),
            None => (rest, false),
        };
        let i: usize = i.parse().map_err(|_| region_err(region))?;
        if i >= self.layout.blocks.len() {
            return Err(region_err(region));
        }
        let s = self.site(i);
        Ok(if crc {
            Region::single(s.field, self.layout.algorithm.width())
        } else {
            Region::single(s.covers.start, s.covers.len())
        })
    }

    fn fix(&self, data: &mut [u8]) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for i in 0..self.layout.blocks.len() {
            if self.site(i).write(data)? {
                out.push(format!("block{i}: crc"));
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
        let w = l.algorithm.width();
        let sigs: Vec<(usize, Vec<u8>)> = l
            .signatures
            .iter()
            .map(|s| (s.offset, data[s.offset..s.offset + s.bytes.len()].to_vec()))
            .collect();
        let blocks: Vec<(usize, u64, Vec<u8>)> = (0..l.blocks.len())
            .map(|i| {
                let s = self.site(i);
                Ok((s.field, s.stored(data)?, data[s.covers.clone()].to_vec()))
            })
            .collect::<Result<_>>()?;
        let mut claimed: Vec<_> = sigs.iter().map(|(o, b)| *o..*o + b.len()).collect();
        claimed.extend(blocks.iter().map(|(c, _, d)| *c..*c + w + d.len()));
        let gaps = Gaps::capture(data, &mut claimed);
        let mut out = vec![0u8; data.len()];
        gaps.emit(&mut out);
        for (o, b) in &sigs {
            super::put(&mut out, *o, b);
        }
        for (c, crc, d) in &blocks {
            super::put(&mut out, *c, &crc.to_le_bytes()[..w]);
            super::put(&mut out, c + w, d);
        }
        Ok(out)
    }

    fn contents(&self, data: &[u8]) -> Vec<(String, Vec<u8>)> {
        (0..self.layout.blocks.len())
            .filter_map(|i| {
                let s = self.site(i);
                Some((format!("block:{i}"), data.get(s.covers)?.to_vec()))
            })
            .collect()
    }
}
