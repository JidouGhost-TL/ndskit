//! `KAPH` packs of NITRO-System 3D files, in two layouts (usually stored LZ-compressed,
//! which the caller undoes first).
//!
//! Both start with `"KAPH"` and a zero u32.
//!
//! **Sized** (the loader walks eight slots: a zero size leaves the slot's runtime
//! pointer null, otherwise the pointer is the cursor, starting at `+0x58` and advanced
//! by the size; slots 0–5 go through the 3D resource setup):
//!
//! | offset | size | field                                                     |
//! |--------|------|-----------------------------------------------------------|
//! | 0x8    | 16   | u16 count per slot (the slot file's dictionary size)      |
//! | 0x18   | 32   | u32 size per slot                                         |
//! | 0x38   | 32   | zero (runtime pointer slots)                              |
//! | 0x58   |      | the non-empty slots' files back to back, in slot order    |
//!
//! **Indexed** (the loader relocates eight slot offsets, −1 meaning absent; each names a
//! table `u32 n, u32 offsets[n], u32 sizes[n]`, and a getter returns member `idx` of a
//! slot):
//!
//! | offset | size | field                                            |
//! |--------|------|--------------------------------------------------|
//! | 0x8    | 32   | u32 table offset per slot, `0xFFFFFFFF` = absent |
//! | 0x28   |      | the present slots' tables, contiguous, in order  |
//!
//! Members follow in slot then index order, each at a 32-byte boundary (zero fill); the
//! file ends zero-filled to 32 bytes.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{align, err, u32le, Member, Result};
use formatkit_layout::{
    pack_fixed_record_table, parse_fixed_record_table, FixedRecordInput, FixedRecordTableSpec,
    IntFieldSpec, PackPolicy, SizeMode, TableTermination,
};

pub const MAGIC: &[u8; 4] = b"KAPH";
pub const SLOTS: usize = 8;

const SIZED_SPEC: FixedRecordTableSpec = FixedRecordTableSpec::new(
    4,
    0x18,
    SLOTS,
    Some(IntFieldSpec::u32_le(0)),
    SizeMode::cumulative_from(formatkit_layout::OffsetBase::Fixed(0x58)),
    TableTermination::Counted(SLOTS),
);

/// A sized-layout pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizedPack {
    /// The 16 bytes at 0x8 (per-slot u16 counts).
    pub counts: [u8; 16],
    /// Each slot's file (empty = absent).
    pub slots: [Vec<u8>; SLOTS],
}

/// An indexed-layout pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedPack {
    /// Each slot's members (`None` = absent slot).
    pub slots: [Option<Vec<Vec<u8>>>; SLOTS],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kaph {
    Sized(SizedPack),
    Indexed(IndexedPack),
}

pub fn is_kaph(data: &[u8]) -> bool {
    data.len() >= 0x28 && data.starts_with(MAGIC)
}

impl Kaph {
    /// Strict parse: sized when the pointer slots are zero and the sizes add up to the
    /// file exactly, else indexed.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !is_kaph(data) || u32le(data, 4)? != 0 {
            return err("KAPH: bad magic");
        }
        if data.len() >= 0x58 && data[0x38..0x58].iter().all(|&b| b == 0) {
            if let Ok(rows) = parse_fixed_record_table(data, &SIZED_SPEC) {
                if rows.last().and_then(|r| r.end()) == Some(data.len() as u64) {
                    let mut slots: [Vec<u8>; SLOTS] = Default::default();
                    for row in rows {
                        slots[row.index] = row.payload(data).unwrap_or(&[]).to_vec();
                    }
                    return Ok(Self::Sized(SizedPack {
                        counts: data[8..0x18].try_into().unwrap(),
                        slots,
                    }));
                }
            }
        }
        IndexedPack::parse(data).map(Self::Indexed)
    }

    pub fn layout(&self) -> &'static str {
        match self {
            Self::Sized(_) => "sized",
            Self::Indexed(_) => "indexed",
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::Sized(s) => {
                let mut header = [0u8; 0x18];
                header[..4].copy_from_slice(MAGIC);
                header[8..0x18].copy_from_slice(&s.counts);
                let inputs: Vec<FixedRecordInput<'_>> = s
                    .slots
                    .iter()
                    .map(|d| FixedRecordInput {
                        name: None,
                        key: None,
                        payload: d.as_slice(),
                        record_template: None,
                    })
                    .collect();
                pack_fixed_record_table(&SIZED_SPEC, &PackPolicy::TIGHT, &header, &inputs)
                    .expect("KAPH sized pack fits in u32")
            }
            Self::Indexed(x) => x.layout_bytes().0,
        }
    }

    /// Members: sized slots are `index = slot`; indexed members are numbered in file
    /// order and named `<slot>/<idx>`.
    pub fn members(&self) -> Vec<Member> {
        match self {
            Self::Sized(s) => {
                let mut p = 0x58;
                let mut out = Vec::new();
                for (k, d) in s.slots.iter().enumerate() {
                    if !d.is_empty() {
                        out.push(Member {
                            index: k,
                            name: Some(format!("slot{k}")),
                            offset: p,
                            stored: d.clone(),
                            codec: None,
                        });
                    }
                    p += d.len();
                }
                out
            }
            Self::Indexed(x) => {
                let offs = x.layout_bytes().1;
                let mut out = Vec::new();
                let mut it = offs.into_iter();
                for (k, slot) in x.slots.iter().enumerate() {
                    for (i, d) in slot.iter().flatten().enumerate() {
                        out.push(Member {
                            index: out.len(),
                            name: Some(format!("slot{k}/{i:03}")),
                            offset: it.next().unwrap(),
                            stored: d.clone(),
                            codec: None,
                        });
                    }
                }
                out
            }
        }
    }
}

impl IndexedPack {
    fn parse(data: &[u8]) -> Result<Self> {
        let mut slots: [Option<Vec<Vec<u8>>>; SLOTS] = Default::default();
        for (k, slot) in slots.iter_mut().enumerate() {
            let o = u32le(data, 8 + 4 * k)?;
            if o == u32::MAX {
                continue;
            }
            let o = o as usize;
            let n = u32le(data, o)? as usize;
            if n == 0 || n > 0x10000 {
                return err(format!("KAPH: slot {k} count {n}"));
            }
            let mut ms = Vec::with_capacity(n);
            for i in 0..n {
                let mo = u32le(data, o + 4 + 4 * i)? as usize;
                let sz = u32le(data, o + 4 + 4 * n + 4 * i)? as usize;
                let d = data.get(mo..mo.saturating_add(sz)).ok_or_else(|| {
                    crate::ArchiveError(format!("KAPH: member {k}/{i} past the end"))
                })?;
                ms.push(d.to_vec());
            }
            *slot = Some(ms);
        }
        if slots.iter().all(Option::is_none) {
            return err("KAPH: no slots");
        }
        let p = Self { slots };
        if p.layout_bytes().0 != data {
            return err("KAPH: indexed layout differs from the canonical writer");
        }
        Ok(p)
    }

    /// The file bytes and each member's offset.
    fn layout_bytes(&self) -> (Vec<u8>, Vec<usize>) {
        let mut v = MAGIC.to_vec();
        v.extend_from_slice(&[0; 4]);
        let mut p = 0x28;
        let mut table_at = [usize::MAX; SLOTS];
        for (k, s) in self.slots.iter().enumerate() {
            if let Some(ms) = s {
                table_at[k] = p;
                p += 4 + 8 * ms.len();
            }
        }
        for t in table_at {
            let w = if t == usize::MAX { u32::MAX } else { t as u32 };
            v.extend_from_slice(&w.to_le_bytes());
        }
        let mut body = Vec::new();
        let mut cur = p;
        let mut offs = Vec::new();
        for ms in self.slots.iter().flatten() {
            v.extend_from_slice(&(ms.len() as u32).to_le_bytes());
            let mut mo = Vec::with_capacity(ms.len());
            for d in ms {
                let q = align(cur, 32);
                body.resize(body.len() + (q - cur), 0);
                mo.push(q);
                offs.push(q);
                body.extend_from_slice(d);
                cur = q + d.len();
            }
            for o in &mo {
                v.extend_from_slice(&(*o as u32).to_le_bytes());
            }
            for d in ms {
                v.extend_from_slice(&(d.len() as u32).to_le_bytes());
            }
        }
        body.resize(body.len() + (align(cur, 32) - cur), 0);
        v.extend_from_slice(&body);
        (v, offs)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn both_layouts_round_trip() {
        let mut slots: [Option<Vec<Vec<u8>>>; SLOTS] = Default::default();
        slots[0] = Some(vec![b"BCA0xyz".to_vec()]);
        slots[7] = Some(vec![b"BMD0a".to_vec(), b"BTX0bb".to_vec()]);
        let k = Kaph::Indexed(IndexedPack { slots });
        let b = k.to_bytes();
        assert_eq!(b.len() % 32, 0);
        let p = Kaph::parse(&b).unwrap();
        assert_eq!(p, k);
        let m = p.members();
        assert_eq!(&b[m[2].offset..m[2].offset + 6], b"BTX0bb");
        let mut s: [Vec<u8>; SLOTS] = Default::default();
        s[5] = b"BMD0model".to_vec();
        let k = Kaph::Sized(SizedPack {
            counts: [0; 16],
            slots: s,
        });
        let b = k.to_bytes();
        assert_eq!(Kaph::parse(&b).unwrap(), k);
    }
}
