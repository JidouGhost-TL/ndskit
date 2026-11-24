//! `TBLS` (stored `SLBT`, `.atb`): a tile bank, the character data an AOBJ draws from.
//!
//! ## Layout
//!
//! Read by the tile-bank stream constructor in the decompiled program (stream reads:
//! `u32`, `u8`, `u32`, the size list, then the data; it LZ77-decompresses when the flag is
//! set and copies each entry into its own VRAM-block-aligned slot, zero-filling the rest
//! of the slot).
//!
//! ```text
//! "SLBT"
//! u32  data_size          bytes of tile data once decompressed
//! u8   compressed         0 = raw, 1 = LZ77 (tag 0x10) stream
//! u32  entry count        revision `Sized` only
//! u32  entry sizes[count] revision `Sized` only; they sum to data_size
//! compressed: u32 stream length + stream    raw: data_size bytes
//! ```
//!
//! The decompiled program reads the `Sized` revision. Files of an earlier revision in the
//! corpus have no entry list (inferred from the corpus: the remaining bytes match the
//! data exactly). Files carry no revision number, so the parser keeps the revision whose
//! grammar consumes the file exactly and rejects a file both grammars would read.

use serde_json::{json, Value};

use crate::stream::{Reader, Writer};
use crate::{unlz, ObjError, Result};

const MAGIC: &[u8; 4] = b"SLBT";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Revision {
    /// No entry list (corpus only).
    Plain,
    /// An entry-size list before the data (the decompiled reader).
    Sized,
}

impl Revision {
    pub fn name(self) -> &'static str {
        match self {
            Revision::Plain => "plain",
            Revision::Sized => "sized",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tbls {
    pub revision: Revision,
    pub data_size: u32,
    /// The flag byte as stored (0 or 1).
    pub compressed: u8,
    /// Entry sizes ([`Revision::Sized`] only).
    pub entries: Option<Vec<u32>>,
    /// The stored payload: the LZ77 stream when compressed, else the tile data.
    pub payload: Vec<u8>,
}

fn read(data: &[u8], revision: Revision) -> Result<Tbls> {
    let mut r = Reader::new(data);
    r.magic(MAGIC)?;
    let data_size = r.u32("data size")?;
    let compressed = r.u8("compressed flag")?;
    if compressed > 1 {
        return Err(ObjError::Invalid(format!(
            "TBLS: compressed flag {compressed}"
        )));
    }
    let entries = match revision {
        Revision::Plain => None,
        Revision::Sized => {
            let n = r.count(4, "entry count")?;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                v.push(r.u32("entry size")?);
            }
            let sum: u64 = v.iter().map(|&s| u64::from(s)).sum();
            if sum != u64::from(data_size) {
                return Err(ObjError::Invalid(format!(
                    "TBLS: entry sizes sum to {sum}, data size is {data_size}"
                )));
            }
            Some(v)
        }
    };
    let n = if compressed == 1 {
        r.u32("stream length")? as usize
    } else {
        data_size as usize
    };
    let payload = r.bytes(n, "tile data")?.to_vec();
    r.finish()?;
    Ok(Tbls {
        revision,
        data_size,
        compressed,
        entries,
        payload,
    })
}

impl Tbls {
    pub fn parse(data: &[u8]) -> Result<Tbls> {
        let t = match (read(data, Revision::Plain), read(data, Revision::Sized)) {
            (Ok(_), Ok(_)) => {
                return Err(ObjError::Invalid(
                    "TBLS: both revisions read the file; revision is ambiguous".into(),
                ))
            }
            (Ok(t), Err(_)) | (Err(_), Ok(t)) => t,
            (Err(_), Err(e)) => return Err(e),
        };
        if t.compressed == 1 {
            t.tile_data()?;
        }
        Ok(t)
    }

    /// The tile data (decompressed when stored compressed).
    pub fn tile_data(&self) -> Result<Vec<u8>> {
        if self.compressed == 1 {
            unlz(&self.payload, self.data_size as usize, "TBLS stream")
        } else {
            Ok(self.payload.clone())
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.bytes(MAGIC);
        w.u32(self.data_size);
        w.u8(self.compressed);
        if let Some(e) = &self.entries {
            w.len(e.len());
            e.iter().for_each(|&s| w.u32(s));
        }
        if self.compressed == 1 {
            w.len(self.payload.len());
        }
        w.bytes(&self.payload);
        w.0
    }

    pub fn to_json(&self) -> Value {
        json!({
            "class": "TBLS",
            "revision": self.revision.name(),
            "data_size": self.data_size,
            "compressed": self.compressed == 1,
            "stored_bytes": self.payload.len(),
            "entries": self.entries,
        })
    }
}
