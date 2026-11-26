//! Fixed-width string records: a file that is `n` records of `width` bytes, each a
//! printable ASCII string followed by zero padding to the record end (corpus-derived; e.g.
//! one product's sound-cue key maps, six 50-byte records of `"STRM/<cue>"`).
//!
//! [`FixedRecords::detect`] takes the smallest width from [`MIN_WIDTH`] to [`MAX_WIDTH`]
//! that divides the file into at least [`MIN_RECORDS`] such records, every one with at
//! least [`MIN_CHARS`] characters and at least one padding byte. The strings are written
//! back padded to the same width, so the file is rebuilt byte-identically.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};

pub const MIN_WIDTH: usize = 8;
pub const MAX_WIDTH: usize = 256;
pub const MIN_RECORDS: usize = 2;
pub const MIN_CHARS: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedRecords {
    pub width: usize,
    pub records: Vec<String>,
}

fn record_ok(r: &[u8]) -> Option<&str> {
    let end = r.iter().position(|&b| b == 0)?;
    if end < MIN_CHARS || r[end..].iter().any(|&b| b != 0) {
        return None;
    }
    let s = &r[..end];
    s.iter()
        .all(|&b| (0x20..0x7f).contains(&b))
        .then(|| core::str::from_utf8(s).ok())
        .flatten()
}

impl FixedRecords {
    /// The smallest record width that reads `d` as fixed-width string records.
    pub fn detect(d: &[u8]) -> Option<Self> {
        (MIN_WIDTH..=MAX_WIDTH.min(d.len() / MIN_RECORDS)).find_map(|w| {
            if !d.len().is_multiple_of(w) {
                return None;
            }
            let records: Option<Vec<String>> = d
                .chunks_exact(w)
                .map(|r| record_ok(r).map(String::from))
                .collect();
            records.map(|records| Self { width: w, records })
        })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(self.width * self.records.len());
        for r in &self.records {
            if r.len() >= self.width || !r.bytes().all(|b| (0x20..0x7f).contains(&b)) {
                return Err(Error::InvalidField {
                    what: "fixed record string",
                    value: r.len() as u64,
                });
            }
            out.extend_from_slice(r.as_bytes());
            out.resize(out.len() + self.width - r.len(), 0);
        }
        Ok(out)
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "format": "fixed-records",
            "width": self.width,
            "records": self.records,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_and_roundtrip() {
        let mut d = Vec::new();
        for s in ["STRM/FLIPPERLDRY", "STRM/TILT_BH", "STRM/X1"] {
            d.extend_from_slice(s.as_bytes());
            d.resize(d.len() + 50 - s.len(), 0);
        }
        let t = FixedRecords::detect(&d).unwrap();
        assert_eq!(t.width, 50);
        assert_eq!(t.records[1], "STRM/TILT_BH");
        assert_eq!(t.to_bytes().unwrap(), d);
    }

    #[test]
    fn rejects_binary_and_unpadded() {
        assert!(FixedRecords::detect(&[0x41; 64]).is_none());
        assert!(FixedRecords::detect(&[0; 64]).is_none());
        let mut d = b"AB\0\0\0\0\0\0".to_vec();
        d.extend_from_slice(b"CD\0\0\0\x01\0\0");
        assert!(FixedRecords::detect(&d).is_none());
    }
}
