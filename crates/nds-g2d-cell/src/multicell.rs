//! NMCR multi-cell bank block `MCBK` (BinaryFormat chapter 7; `g2d_MultiCell_data.h`).
//!
//! `NNSG2dMultiCellDataBank` (20 bytes) points at the `NNSG2dMultiCellData` array and the
//! `NNSG2dMultiCellHierarchyData` (node) array, both relative to the bank; each
//! multi-cell's `pHierDataArray` is relative to the node array head.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::layout::{at, elem, Canvas, Gap, Reader};
use crate::userex::{check_count, UserExBlock};
use crate::{Bank, Error, Result};

/// `NNSG2dMCAnimationPlayMode` (node attribute bits 0–3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McPlayMode {
    /// Restart the node's cell animation.
    Reset,
    /// Keep playing.
    Continue,
    /// Hold.
    Pause,
}

impl McPlayMode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Reset => "reset",
            Self::Continue => "continue",
            Self::Pause => "pause",
        }
    }
}

/// `NNSG2dMultiCellHierarchyData`: one node (a cell animation placed in the multi-cell).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MultiCellNode {
    /// Sequence of the bound cell animation (NANR).
    pub anim_sequence_idx: u16,
    pub x: i16,
    pub y: i16,
    /// `nodeAttr` as stored.
    pub node_attr: u16,
}

impl MultiCellNode {
    pub fn play_mode(&self) -> McPlayMode {
        match self.node_attr & 0x0F {
            0 => McPlayMode::Reset,
            1 => McPlayMode::Continue,
            _ => McPlayMode::Pause,
        }
    }
    /// Visibility flag (bit 5).
    pub fn visible(&self) -> bool {
        (self.node_attr >> 5) & 1 != 0
    }
    /// Cell animation instance number (bits 8–15).
    pub fn cell_anim_idx(&self) -> u8 {
        (self.node_attr >> 8) as u8
    }
}

/// `NNSG2dMultiCellData`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiCell {
    /// `numCellAnim`: cell animation instances needed.
    pub num_cell_anim: u16,
    /// `pHierDataArray`, relative to the node array head.
    pub nodes_offset: u32,
    pub nodes: Vec<MultiCellNode>,
}

/// `NNSG2dMultiCellDataBank`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiCellBank {
    /// `pad16` as stored (normally `0xBEEF`).
    pub pad16: u16,
    /// `pMultiCellDataArray`.
    pub multicells_offset: u32,
    /// `pHierarchyDataArray`.
    pub nodes_offset: u32,
    pub string_bank: u32,
    pub extended: Option<(u32, UserExBlock)>,
    pub multicells: Vec<MultiCell>,
    pub gaps: Vec<Gap>,
    pub size: u32,
}

const HEADER: usize = 20;

impl MultiCellBank {
    /// Recompute offsets in converter order: multi-cells, nodes, extension data.
    pub fn relayout(&mut self) {
        self.multicells_offset = HEADER as u32;
        self.nodes_offset = (HEADER + 8 * self.multicells.len()) as u32;
        let mut p = 0usize;
        for m in &mut self.multicells {
            m.nodes_offset = p as u32;
            p += 8 * m.nodes.len();
        }
        let mut end = self.nodes_offset as usize + p;
        if let Some((o, b)) = &mut self.extended {
            *o = end as u32;
            end += b.relayout();
            // Every multi-cell UCAT block in the corpus declares blkSize 12 (header plus
            // the two counts) whatever its real length; follow that.
            if let UserExBlock::CellAttr { block_size, .. } = b {
                *block_size = 12;
            }
        }
        self.gaps.clear();
        self.size = end as u32;
    }
}

impl Bank for MultiCellBank {
    const BLOCK: [u8; 4] = *b"MCBK";

    fn parse_payload(p: &[u8]) -> Result<Self> {
        let mut r = Reader::new(p);
        let n = r.u16("numMultiCellData", 0)? as usize;
        let pad16 = r.u16("pad16", 2)?;
        let multicells_offset = r.u32("pMultiCellDataArray", 4)?;
        let nodes_offset = r.u32("pHierarchyDataArray", 8)?;
        let string_bank = r.u32("pStringBank", 12)?;
        let p_ext = r.u32("pExtendedData", 16)?;
        check_count("numMultiCellData", n)?;
        let mut multicells = Vec::with_capacity(n);
        for i in 0..n {
            let m = elem("multi-cell", multicells_offset as usize, i, 8)?;
            let nn = r.u16("numNodes", m)? as usize;
            let num_cell_anim = r.u16("numCellAnim", m + 2)?;
            let off = r.u32("pHierDataArray", m + 4)?;
            let base = at("node array", nodes_offset as usize, off)?;
            let mut nodes = Vec::with_capacity(nn);
            for j in 0..nn {
                let e = elem("node", base, j, 8)?;
                let node = MultiCellNode {
                    anim_sequence_idx: r.u16("animSequenceIdx", e)?,
                    x: r.i16("posX", e + 2)?,
                    y: r.i16("posY", e + 4)?,
                    node_attr: r.u16("nodeAttr", e + 6)?,
                };
                if node.node_attr & 0x0F > 2 || node.node_attr & 0x00D0 != 0 {
                    return Err(Error::Invalid {
                        what: "nodeAttr",
                        value: node.node_attr as u32,
                    });
                }
                nodes.push(node);
            }
            multicells.push(MultiCell {
                num_cell_anim,
                nodes_offset: off,
                nodes,
            });
        }
        let extended = if p_ext != 0 {
            Some((p_ext, UserExBlock::parse(&mut r, p_ext as usize)?))
        } else {
            None
        };
        Ok(Self {
            pad16,
            multicells_offset,
            nodes_offset,
            string_bank,
            extended,
            multicells,
            gaps: r.gaps(),
            size: p.len() as u32,
        })
    }

    fn to_payload(&self) -> Result<Vec<u8>> {
        let mut c = Canvas::new(self.size as usize);
        c.u16("numMultiCellData", 0, self.multicells.len() as u16)?;
        c.u16("pad16", 2, self.pad16)?;
        c.u32("pMultiCellDataArray", 4, self.multicells_offset)?;
        c.u32("pHierarchyDataArray", 8, self.nodes_offset)?;
        c.u32("pStringBank", 12, self.string_bank)?;
        c.u32(
            "pExtendedData",
            16,
            self.extended.as_ref().map_or(0, |e| e.0),
        )?;
        for (i, m) in self.multicells.iter().enumerate() {
            let e = elem("multi-cell", self.multicells_offset as usize, i, 8)?;
            c.u16("numNodes", e, m.nodes.len() as u16)?;
            c.u16("numCellAnim", e + 2, m.num_cell_anim)?;
            c.u32("pHierDataArray", e + 4, m.nodes_offset)?;
            let base = at("node array", self.nodes_offset as usize, m.nodes_offset)?;
            for (j, n) in m.nodes.iter().enumerate() {
                let ne = elem("node", base, j, 8)?;
                c.u16("animSequenceIdx", ne, n.anim_sequence_idx)?;
                c.u16("posX", ne + 2, n.x as u16)?;
                c.u16("posY", ne + 4, n.y as u16)?;
                c.u16("nodeAttr", ne + 6, n.node_attr)?;
            }
        }
        if let Some((o, b)) = &self.extended {
            b.write(&mut c, *o as usize)?;
        }
        c.gaps(&self.gaps)?;
        Ok(c.into_bytes())
    }
}
