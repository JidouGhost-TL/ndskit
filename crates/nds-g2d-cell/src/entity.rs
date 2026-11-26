//! NENR entity bank block `ENBK` (BinaryFormat chapter 8; `g2d_Entity_data.h`;
//! `BuildNENR_Manual.pdf`).
//!
//! `NNSG2dEntityDataBank` (20 bytes) points at the `NNSG2dEntityData` array (12 bytes
//! each: `NNSG2dEntityAnimData` + `type`) and the shared `u16` sequence-number array,
//! both relative to the bank. Each entity's `pAnimSequenceIdxArray` is read relative to
//! the bank's sequence-number array head, the same convention as the multi-cell node
//! array. No corpus sample exists, so that base is not yet confirmed by data.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::layout::{align4, at, elem, pad_gap, Canvas, Gap, Reader};
use crate::userex::{check_count, UserExBlock};
use crate::{Bank, Error, Result};

/// `NNSG2dEntityType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityType {
    Cell,
    MultiCell,
}

/// `NNSG2dEntityData`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity {
    /// `NNSG2dEntityAnimData.pad16` as stored.
    pub pad16: u16,
    /// `pAnimSequenceIdxArray`, relative to the bank's sequence-number array.
    pub sequences_offset: u32,
    /// Animation sequence numbers, in entity order.
    pub sequences: Vec<u16>,
    pub entity_type: EntityType,
}

/// `NNSG2dEntityDataBank`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityBank {
    pub pad16: u16,
    /// `pEntityDataArray`.
    pub entities_offset: u32,
    /// `pAnimSequenceIdxArray`.
    pub sequences_offset: u32,
    pub string_bank: u32,
    pub extended: Option<(u32, UserExBlock)>,
    pub entities: Vec<Entity>,
    pub gaps: Vec<Gap>,
    pub size: u32,
}

const HEADER: usize = 20;

impl EntityBank {
    /// Recompute offsets: entities, then the packed sequence numbers (zero-padded to 4),
    /// then extension data.
    pub fn relayout(&mut self) {
        self.entities_offset = HEADER as u32;
        self.sequences_offset = (HEADER + 12 * self.entities.len()) as u32;
        let mut p = 0usize;
        for e in &mut self.entities {
            e.sequences_offset = p as u32;
            p += 2 * e.sequences.len();
        }
        let idx_end = self.sequences_offset as usize + p;
        let mut end = align4(idx_end);
        self.gaps = pad_gap(idx_end, end, 0);
        if let Some((o, b)) = &mut self.extended {
            *o = end as u32;
            end += b.relayout();
        }
        self.size = end as u32;
    }
}

impl Bank for EntityBank {
    const BLOCK: [u8; 4] = *b"ENBK";

    fn parse_payload(p: &[u8]) -> Result<Self> {
        let mut r = Reader::new(p);
        let n = r.u16("numEntityDatas", 0)? as usize;
        let pad16 = r.u16("pad16", 2)?;
        let entities_offset = r.u32("pEntityDataArray", 4)?;
        let sequences_offset = r.u32("pAnimSequenceIdxArray", 8)?;
        let string_bank = r.u32("pStringBank", 12)?;
        let p_ext = r.u32("pExtendedData", 16)?;
        check_count("numEntityDatas", n)?;
        let mut entities = Vec::with_capacity(n);
        for i in 0..n {
            let e = elem("entity", entities_offset as usize, i, 12)?;
            let ns = r.u16("numAnimSequence", e)? as usize;
            let epad = r.u16("pad16", e + 2)?;
            let off = r.u32("pAnimSequenceIdxArray", e + 4)?;
            let t = r.u32("type", e + 8)?;
            let entity_type = match t {
                1 => EntityType::Cell,
                2 => EntityType::MultiCell,
                _ => {
                    return Err(Error::Invalid {
                        what: "NNSG2dEntityType",
                        value: t,
                    })
                }
            };
            let base = at("sequence numbers", sequences_offset as usize, off)?;
            let sequences = (0..ns)
                .map(|j| r.u16("sequence number", elem("sequence number", base, j, 2)?))
                .collect::<Result<Vec<_>>>()?;
            entities.push(Entity {
                pad16: epad,
                sequences_offset: off,
                sequences,
                entity_type,
            });
        }
        let extended = if p_ext != 0 {
            Some((p_ext, UserExBlock::parse(&mut r, p_ext as usize)?))
        } else {
            None
        };
        Ok(Self {
            pad16,
            entities_offset,
            sequences_offset,
            string_bank,
            extended,
            entities,
            gaps: r.gaps(),
            size: p.len() as u32,
        })
    }

    fn to_payload(&self) -> Result<Vec<u8>> {
        let mut c = Canvas::new(self.size as usize);
        c.u16("numEntityDatas", 0, self.entities.len() as u16)?;
        c.u16("pad16", 2, self.pad16)?;
        c.u32("pEntityDataArray", 4, self.entities_offset)?;
        c.u32("pAnimSequenceIdxArray", 8, self.sequences_offset)?;
        c.u32("pStringBank", 12, self.string_bank)?;
        c.u32(
            "pExtendedData",
            16,
            self.extended.as_ref().map_or(0, |e| e.0),
        )?;
        for (i, en) in self.entities.iter().enumerate() {
            let e = elem("entity", self.entities_offset as usize, i, 12)?;
            c.u16("numAnimSequence", e, en.sequences.len() as u16)?;
            c.u16("pad16", e + 2, en.pad16)?;
            c.u32("pAnimSequenceIdxArray", e + 4, en.sequences_offset)?;
            c.u32("type", e + 8, en.entity_type as u32 + 1)?;
            let base = at(
                "sequence numbers",
                self.sequences_offset as usize,
                en.sequences_offset,
            )?;
            for (j, s) in en.sequences.iter().enumerate() {
                c.u16("sequence number", elem("sequence number", base, j, 2)?, *s)?;
            }
        }
        if let Some((o, b)) = &self.extended {
            b.write(&mut c, *o as usize)?;
        }
        c.gaps(&self.gaps)?;
        Ok(c.into_bytes())
    }
}
