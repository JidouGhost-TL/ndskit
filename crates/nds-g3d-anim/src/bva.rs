//! `.nsbva` visibility animation (`BVA0` / block `VIS0`).
//!
//! Source: `G3D_BinaryFormat.pdf` §3.6 (VisAnm pseudo-struct, table 3-44) and
//! `res_struct.h` `NNSG3dResVisAnm`:
//!
//! ```text
//! NNSG3dResAnmHeader anmHeader;   // 'V', 'VA'
//! u16 numFrame; u16 numNode; u16 size; u16 dummy_;
//! u32 visData[1 + (numFrame * numNode >> 5)];
//! ```
//! Bit `frame * numNode + node` (little-endian, LSB first) is node `node`'s visibility at
//! frame `frame`.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};
use serde_json::{json, Value};

use crate::anmset::{Anim, AnimFile, AnmHeader, Codec};
use crate::layout::{Bytes, Canvas, Claims};

/// One visibility animation (`NNSG3dResVisAnm`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisAnm {
    pub header: AnmHeader,
    pub num_frame: u16,
    pub num_node: u16,
    pub dummy: u16,
    /// `visData`, `(size - 12) / 4` words.
    pub vis_data: Vec<u32>,
}

/// A `.nsbva` file.
pub type Nsbva = AnimFile<VisAnm>;

impl VisAnm {
    /// Words the documented formula requires, `1 + (numFrame * numNode >> 5)`. Corpus
    /// files also use the exact `ceil(numFrame * numNode / 32)`, which differs when the
    /// bit count is a multiple of 32; both are accepted.
    pub fn documented_words(num_frame: u16, num_node: u16) -> usize {
        1 + ((num_frame as usize * num_node as usize) >> 5)
    }

    /// Visibility of `node` at `frame`.
    pub fn visible(&self, frame: u16, node: u16) -> bool {
        let bit = frame as usize * self.num_node as usize + node as usize;
        self.vis_data
            .get(bit / 32)
            .is_some_and(|w| w >> (bit % 32) & 1 != 0)
    }

    /// `size`: the structure size in bytes.
    pub fn size(&self) -> usize {
        12 + 4 * self.vis_data.len()
    }

    /// JSON: per node, the visibility of every frame.
    pub fn to_json(&self) -> Value {
        let nodes: Vec<Value> = (0..self.num_node)
            .map(|n| {
                let v: Vec<bool> = (0..self.num_frame).map(|f| self.visible(f, n)).collect();
                json!({ "node": n, "visible": v })
            })
            .collect();
        json!({
            "num_frame": self.num_frame,
            "num_node": self.num_node,
            "revision": self.header.revision,
            "nodes": nodes,
        })
    }
}

impl Anim for VisAnm {
    const FILE_SIG: [u8; 4] = *b"BVA0";
    const BLOCK_KIND: [u8; 4] = *b"VIS0";
    const CATEGORY0: u8 = b'V';
    const CATEGORY1: [u8; 2] = *b"VA";
}

impl Codec for VisAnm {
    fn parse(b: &Bytes, at: usize, claims: &mut Claims) -> Result<Self> {
        let header = AnmHeader::parse(b, at, Self::CATEGORY0, &Self::CATEGORY1)?;
        let num_frame = b.u16(at + 4)?;
        let num_node = b.u16(at + 6)?;
        let size = b.u16(at + 8)? as usize;
        let dummy = b.u16(at + 10)?;
        if size < 12 || !size.is_multiple_of(4) {
            return Err(Error::InvalidField {
                what: "VisAnm size",
                value: size as u64,
            });
        }
        let words = (size - 12) / 4;
        let bits = num_frame as usize * num_node as usize;
        if words != Self::documented_words(num_frame, num_node) && words != bits.div_ceil(32) {
            return Err(Error::Malformed(format!(
                "VisAnm holds {words} words, {num_frame} frames x {num_node} nodes needs {}",
                Self::documented_words(num_frame, num_node)
            )));
        }
        let raw = b.slice(at + 12, words * 4)?;
        let vis_data = raw
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        claims.claim(at, size);
        Ok(Self {
            header,
            num_frame,
            num_node,
            dummy,
            vis_data,
        })
    }

    fn write(&self, c: &mut Canvas, at: usize) -> Result<()> {
        self.header.write(c, at)?;
        c.u16(at + 4, self.num_frame)?;
        c.u16(at + 6, self.num_node)?;
        c.u16(at + 8, self.size() as u16)?;
        c.u16(at + 10, self.dummy)?;
        for (i, w) in self.vis_data.iter().enumerate() {
            c.u32(at + 12 + 4 * i, *w)?;
        }
        Ok(())
    }
}
