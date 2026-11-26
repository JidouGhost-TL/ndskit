//! Container family codecs.
//!
//! | family | units | integrity | redundancy |
//! |---|---|---|---|
//! | [`BlockJournal`] | fixed-size blocks, each a chunk of a numbered file | sum8 pair per block, magic, version, generation toggle and complement, block map | copy-on-write: newest write counter wins |
//! | [`SlotRecords`] | N records at a fixed stride | one checksum per record, magic | none; a bad slot reads as empty |
//! | [`CopyPairRecords`] | named records, stored in two or more full copies | `1 + Σ payload` per record, "used" flag | first copy unless it fails, then the next |
//! | [`CrcChainedBlocks`] | a single image: head/tail signatures and a chain of `{crc16, data}` blocks | CRC-16/CCITT with a program-chosen seed per block | none |
//! | [`FlashDirectory`] | superblocks holding a directory of named files with allocations | CRC-32 per file and per superblock (field zeroed) | identical superblock copies; copy-on-write file allocations |
#[allow(unused_imports)]
use crate::prelude::*;

mod block_journal;
mod copy_pair;
mod crc_chain;
mod flash_dir;
mod slot_records;

pub use block_journal::{BlockJournal, JournalLayout};
pub use copy_pair::{CopyPairLayout, CopyPairRecords};
pub use crc_chain::{CrcChainLayout, CrcChainedBlocks};
pub use flash_dir::{FlashDirLayout, FlashDirectory};
pub use slot_records::{SlotLayout, SlotRecords};

use core::ops::Range;

use formatkit_core::{bytes_at, Error, Result};
use serde_json::Value as Json;

use crate::checksum::Algorithm;
use crate::field::{json_usize, parse_uint, unhex};
use crate::map::FieldMap;
use crate::{Family, SaveFormat};

/// Open the codec a map selects.
pub fn open(map: &FieldMap) -> Result<Box<dyn SaveFormat>> {
    let fields = map.fields.clone();
    let device = map.device_bytes;
    Ok(match map.family {
        Family::BlockJournal => Box::new(BlockJournal::new(
            JournalLayout::from_json(&map.layout)?,
            device,
            fields,
        )?),
        Family::SlotRecords => Box::new(SlotRecords::new(
            SlotLayout::from_json(&map.layout)?,
            device,
            fields,
        )?),
        Family::CopyPairRecords => Box::new(CopyPairRecords::new(
            CopyPairLayout::from_json(&map.layout)?,
            device,
            fields,
        )?),
        Family::CrcChainedBlocks => Box::new(CrcChainedBlocks::new(
            CrcChainLayout::from_json(&map.layout)?,
            device,
            fields,
        )?),
        Family::FlashDirectory => Box::new(FlashDirectory::new(
            FlashDirLayout::from_json(&map.layout)?,
            device,
            fields,
        )?),
    })
}

/// A fixed byte signature at an offset (relative to its unit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub name: String,
    pub offset: usize,
    pub bytes: Vec<u8>,
}

impl Signature {
    /// `{"name"?, "offset", "ascii": "..."}` or `{"name"?, "offset", "hex": "..."}`.
    pub(crate) fn from_json(v: &Json, default_name: &str) -> Result<Self> {
        let offset = json_usize(v.get("offset"))
            .ok_or_else(|| Error::Malformed("signature without offset".into()))?;
        let bytes = signature_bytes(v)?;
        if bytes.is_empty() {
            return Err(Error::Malformed("empty signature".into()));
        }
        Ok(Self {
            name: v
                .get("name")
                .and_then(Json::as_str)
                .unwrap_or(default_name)
                .to_string(),
            offset,
            bytes,
        })
    }

    pub(crate) fn matches(&self, data: &[u8], base: usize) -> bool {
        bytes_at(data, base + self.offset, self.bytes.len()).ok() == Some(&self.bytes[..])
    }
}

pub(crate) fn signature_bytes(v: &Json) -> Result<Vec<u8>> {
    if let Some(s) = v.get("ascii").and_then(Json::as_str) {
        Ok(s.bytes().collect())
    } else if let Some(s) = v.get("hex").and_then(Json::as_str) {
        unhex(s)
    } else {
        Err(Error::Malformed("signature needs ascii or hex".into()))
    }
}

pub(crate) fn req(v: &Json, key: &str) -> Result<usize> {
    json_usize(v.get(key)).ok_or_else(|| Error::Malformed(format!("layout: bad or missing {key}")))
}

pub(crate) fn req_arr<'a>(v: &'a Json, key: &str) -> Result<&'a [Json]> {
    v.get(key)
        .and_then(Json::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| Error::Malformed(format!("layout: missing array {key}")))
}

pub(crate) fn json_u64(v: Option<&Json>) -> Option<u64> {
    match v? {
        Json::Number(n) => n.as_u64(),
        Json::String(s) => parse_uint(s).ok(),
        _ => None,
    }
}

/// `{"algorithm": "sum8-pair" | "one-plus-sum8" | "crc16-ccitt" | "crc32-ieee",
///   "init"?: u16 (crc16), "zero_field"?: bool (crc32)}`.
pub(crate) fn algorithm(v: &Json) -> Result<Algorithm> {
    let name = v
        .get("algorithm")
        .and_then(Json::as_str)
        .ok_or_else(|| Error::Malformed("checksum without algorithm".into()))?;
    Ok(match name {
        "sum8-pair" => Algorithm::Sum8Pair,
        "one-plus-sum8" => Algorithm::OnePlusSum8,
        "crc16-ccitt" => {
            let init = json_u64(v.get("init"))
                .ok_or_else(|| Error::Malformed("crc16-ccitt needs init".into()))?;
            Algorithm::Crc16Ccitt {
                init: u16::try_from(init)
                    .map_err(|_| Error::Malformed("crc16 init exceeds 16 bits".into()))?,
            }
        }
        "crc32-ieee" => Algorithm::Crc32Ieee {
            zero_field: v.get("zero_field").and_then(Json::as_bool).unwrap_or(false),
        },
        other => return Err(Error::Malformed(format!("unknown checksum {other:?}"))),
    })
}

/// Bytes not claimed by any typed structure, kept verbatim so a rewrite is exact.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Gaps(Vec<(usize, Vec<u8>)>);

impl Gaps {
    /// Everything in `0..data.len()` outside `claimed`.
    pub(crate) fn capture(data: &[u8], claimed: &mut [Range<usize>]) -> Self {
        claimed.sort_by_key(|r| r.start);
        let mut out = Vec::new();
        let mut at = 0usize;
        for r in claimed.iter() {
            if r.start > at {
                out.push((at, data[at..r.start.min(data.len())].to_vec()));
            }
            at = at.max(r.end);
        }
        if at < data.len() {
            out.push((at, data[at..].to_vec()));
        }
        Self(out)
    }

    pub(crate) fn emit(&self, out: &mut [u8]) {
        for (at, b) in &self.0 {
            out[*at..*at + b.len()].copy_from_slice(b);
        }
    }
}

pub(crate) fn put(out: &mut [u8], at: usize, b: &[u8]) {
    out[at..at + b.len()].copy_from_slice(b);
}

pub(crate) fn overlaps(claimed: &[Range<usize>]) -> bool {
    let mut v = claimed.to_vec();
    v.sort_by_key(|r| r.start);
    v.windows(2).any(|w| w[0].end > w[1].start)
}

pub(crate) fn hex_u(v: u64, width: usize) -> String {
    format!("{v:0w$x}", w = width * 2)
}
