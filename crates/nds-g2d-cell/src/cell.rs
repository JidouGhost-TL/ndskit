//! NCER cell bank block `CEBK` (BinaryFormat chapter 3; `g2d_Cell_data.h`).
//!
//! Layout (offsets relative to the bank, i.e. the first byte after the block header):
//! `NNSG2dCellDataBank` (24 bytes), the cell array at `pCellDataArrayHead`
//! (`NNSG2dCellData`, 8 bytes, or `NNSG2dCellDataWithBR`, 16 bytes, when
//! `cellBankAttr & NNS_G2D_CELLBK_ATTR_CELLWITHBR`), then the OAM attribute area. Each
//! cell's `pOamAttrArray` is relative to the start of that area, which directly follows
//! the cell array. The OAM area ends 4-byte aligned; `NNSG2dVramTransferData` (with
//! `pCellTransferDataArray` relative to itself) and the extension data follow.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::layout::{align4, at, elem, pad_gap, Canvas, Gap, Reader};
use crate::oam::OamAttr;
use crate::userex::{check_count, UserExBlock};
use crate::{Bank, Error, Result};

/// `NNSG2dCharacterDataMapingType`: how character names address character data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MappingMode {
    OneD32,
    OneD64,
    OneD128,
    OneD256,
    TwoD,
    /// A value outside the enumeration, kept as stored. Some early converter outputs
    /// in the corpus hold what look like uninitialized values here.
    Undefined(u32),
}

impl MappingMode {
    pub fn from_u32(v: u32) -> Result<Self> {
        Ok(match v {
            0 => Self::OneD32,
            1 => Self::OneD64,
            2 => Self::OneD128,
            3 => Self::OneD256,
            4 => Self::TwoD,
            v => Self::Undefined(v),
        })
    }

    pub fn to_u32(self) -> u32 {
        match self {
            Self::OneD32 => 0,
            Self::OneD64 => 1,
            Self::OneD128 => 2,
            Self::OneD256 => 3,
            Self::TwoD => 4,
            Self::Undefined(v) => v,
        }
    }

    /// Bytes per character name step in 1D mapping (`None` for 2D).
    pub fn boundary(self) -> Option<usize> {
        match self {
            Self::OneD32 => Some(32),
            Self::OneD64 => Some(64),
            Self::OneD128 => Some(128),
            Self::OneD256 => Some(256),
            Self::TwoD | Self::Undefined(_) => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::OneD32 => "1d_32",
            Self::OneD64 => "1d_64",
            Self::OneD128 => "1d_128",
            Self::OneD256 => "1d_256",
            Self::TwoD => "2d",
            Self::Undefined(_) => "undefined",
        }
    }
}

/// `NNSG2dCellBoundingRectS16`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundingRect {
    pub max_x: i16,
    pub max_y: i16,
    pub min_x: i16,
    pub min_y: i16,
}

/// One cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// `cellAttr`: flip usage (bits 8–10), has-bounding-rect (bit 11), bounding sphere
    /// radius >> 2 (bits 0–5).
    pub cell_attr: u16,
    /// `pOamAttrArray`, relative to the OAM area.
    pub oam_offset: u32,
    pub oams: Vec<OamAttr>,
    /// Present when the bank stores `NNSG2dCellDataWithBR`.
    pub bounds: Option<BoundingRect>,
}

impl Cell {
    pub fn flip_h(&self) -> bool {
        (self.cell_attr >> 8) & 1 != 0
    }
    pub fn flip_v(&self) -> bool {
        (self.cell_attr >> 9) & 1 != 0
    }
    pub fn flip_hv(&self) -> bool {
        (self.cell_attr >> 10) & 1 != 0
    }
    pub fn has_bounding_rect(&self) -> bool {
        (self.cell_attr >> 11) & 1 != 0
    }
    /// Bounding sphere radius in pixels (`NNS_G2dGetCellBoundingSphereR`).
    pub fn bounding_radius(&self) -> u8 {
        ((self.cell_attr & 0x3F) << 2) as u8
    }
}

/// `NNSG2dCellVramTransferData`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VramTransferCell {
    /// Offset into the character data.
    pub src_offset: u32,
    pub size: u32,
}

/// `NNSG2dVramTransferData` and its per-cell array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VramTransfer {
    /// `pVramTransferData`.
    pub offset: u32,
    /// `szByteMax`.
    pub max_bytes: u32,
    /// `pCellTransferDataArray`, relative to the `NNSG2dVramTransferData`.
    pub array_offset: u32,
    /// One entry per cell.
    pub cells: Vec<VramTransferCell>,
    /// The bank block ends two bytes into the last entry's `szByte` (corpus-derived: one
    /// converter sizes the block two bytes short). Only the low half is stored; the
    /// runtime reads the full word, whose upper half then lies past the file, and the
    /// value is taken with that half zero. Accepted by the lenient parse only.
    pub last_size_cut: bool,
}

/// `NNSG2dCellDataBank`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellBank {
    /// `cellBankAttr` (bit 0: cells carry bounding rects).
    pub cell_bank_attr: u16,
    /// `pCellDataArrayHead`.
    pub cells_offset: u32,
    pub mapping: MappingMode,
    pub cells: Vec<Cell>,
    pub vram_transfer: Option<VramTransfer>,
    /// `pStringBank` as stored (set at run time; 0 in files).
    pub string_bank: u32,
    /// `pExtendedData` and the block there.
    pub extended: Option<(u32, UserExBlock)>,
    /// Unclaimed payload bytes.
    pub gaps: Vec<Gap>,
    /// Payload size.
    pub size: u32,
}

const HEADER: usize = 24;

impl CellBank {
    pub fn has_bounding_rects(&self) -> bool {
        self.cell_bank_attr & 1 != 0
    }

    fn cell_size(&self) -> usize {
        if self.has_bounding_rects() {
            16
        } else {
            8
        }
    }

    fn oam_area(&self) -> Result<usize> {
        elem(
            "OAM area",
            self.cells_offset as usize,
            self.cells.len(),
            self.cell_size(),
        )
    }

    /// Recompute every offset in the converter's packed order (header, cells, OAMs,
    /// zero padding to 4, VRAM transfer data, extension data), dropping gaps.
    pub fn relayout(&mut self) {
        let has_br = self.cells.iter().any(|c| c.bounds.is_some());
        self.cell_bank_attr = (self.cell_bank_attr & !1) | has_br as u16;
        if has_br {
            for c in &mut self.cells {
                c.bounds.get_or_insert(BoundingRect {
                    max_x: 0,
                    max_y: 0,
                    min_x: 0,
                    min_y: 0,
                });
            }
        }
        self.cells_offset = HEADER as u32;
        let mut p = 0usize;
        for c in &mut self.cells {
            c.oam_offset = p as u32;
            p += 6 * c.oams.len();
        }
        let oam_end = HEADER + self.cell_size() * self.cells.len() + p;
        let mut end = align4(oam_end);
        self.gaps = pad_gap(oam_end, end, 0);
        if let Some(v) = &mut self.vram_transfer {
            v.offset = end as u32;
            v.array_offset = 8;
            v.last_size_cut = false;
            end += 8 + 8 * v.cells.len();
        }
        if let Some((o, b)) = &mut self.extended {
            *o = end as u32;
            end += b.relayout();
        }
        self.size = end as u32;
    }
}

impl CellBank {
    fn parse_bank(p: &[u8], lenient: bool) -> Result<Self> {
        let mut r = Reader::new(p);
        let n = r.u16("numCells", 0)? as usize;
        let cell_bank_attr = r.u16("cellBankAttr", 2)?;
        if !lenient && cell_bank_attr & !1 != 0 {
            return Err(Error::Invalid {
                what: "cellBankAttr",
                value: cell_bank_attr as u32,
            });
        }
        let cells_offset = r.u32("pCellDataArrayHead", 4)?;
        let mapping = MappingMode::from_u32(r.u32("mappingMode", 8)?)?;
        let p_vram = r.u32("pVramTransferData", 12)?;
        let string_bank = r.u32("pStringBank", 16)?;
        let p_ext = r.u32("pExtendedData", 20)?;
        check_count("numCells", n)?;
        let has_br = cell_bank_attr & 1 != 0;
        let size = if has_br { 16 } else { 8 };
        let base = cells_offset as usize;
        let oam_area = elem("OAM area", base, n, size)?;
        let mut cells = Vec::with_capacity(n);
        for i in 0..n {
            let c = elem("cell", base, i, size)?;
            let num = r.u16("numOAMAttrs", c)? as usize;
            let cell_attr = r.u16("cellAttr", c + 2)?;
            // Lenient: one converter carries the bounding-sphere radius into bit 6 (the
            // value it stores there grows with the cell's bounds; corpus-derived). The
            // bit is kept as stored.
            let reserved = if lenient { 0xF080 } else { 0xF0C0 };
            if cell_attr & reserved != 0 {
                return Err(Error::Invalid {
                    what: "cellAttr reserved bits",
                    value: cell_attr as u32,
                });
            }
            let oam_offset = r.u32("pOamAttrArray", c + 4)?;
            let bounds = if has_br {
                Some(BoundingRect {
                    max_x: r.i16("maxX", c + 8)?,
                    max_y: r.i16("maxY", c + 10)?,
                    min_x: r.i16("minX", c + 12)?,
                    min_y: r.i16("minY", c + 14)?,
                })
            } else {
                None
            };
            let o = at("OAM array", oam_area, oam_offset)?;
            let mut oams = Vec::with_capacity(num);
            for j in 0..num {
                let a = elem("OAM attribute", o, j, 6)?;
                let oam = OamAttr {
                    attr0: r.u16("attr0", a)?,
                    attr1: r.u16("attr1", a + 2)?,
                    attr2: r.u16("attr2", a + 4)?,
                };
                oam.validate()?;
                oams.push(oam);
            }
            cells.push(Cell {
                cell_attr,
                oam_offset,
                oams,
                bounds,
            });
        }
        let vram_transfer = if p_vram != 0 {
            let v = p_vram as usize;
            let max_bytes = r.u32("szByteMax", v)?;
            let array_offset = r.u32("pCellTransferDataArray", v + 4)?;
            let a = at("cell transfer array", v, array_offset)?;
            let mut vc = Vec::with_capacity(n);
            let mut last_size_cut = false;
            for i in 0..n {
                let e = elem("cell transfer data", a, i, 8)?;
                let src_offset = r.u32("srcDataOffset", e)?;
                let size = if lenient && n > 0 && i == n - 1 && e + 6 == p.len() {
                    last_size_cut = true;
                    r.u16("szByte", e + 4)? as u32
                } else {
                    r.u32("szByte", e + 4)?
                };
                vc.push(VramTransferCell { src_offset, size });
            }
            Some(VramTransfer {
                offset: p_vram,
                max_bytes,
                array_offset,
                cells: vc,
                last_size_cut,
            })
        } else {
            None
        };
        let extended = if p_ext != 0 {
            Some((p_ext, UserExBlock::parse(&mut r, p_ext as usize)?))
        } else {
            None
        };
        Ok(Self {
            cell_bank_attr,
            cells_offset,
            mapping,
            cells,
            vram_transfer,
            string_bank,
            extended,
            gaps: r.gaps(),
            size: p.len() as u32,
        })
    }
}

impl Bank for CellBank {
    const BLOCK: [u8; 4] = *b"CEBK";

    fn parse_payload(p: &[u8]) -> Result<Self> {
        Self::parse_bank(p, false)
    }

    /// Bits of `cellBankAttr` other than `NNS_G2D_CELLBK_ATTR_CELLWITHBR` are accepted and
    /// kept (an early converter leaves them set, alongside a non-enum `mappingMode`).
    fn parse_payload_lenient(p: &[u8]) -> Result<Self> {
        Self::parse_bank(p, true)
    }

    fn to_payload(&self) -> Result<Vec<u8>> {
        let mut c = Canvas::new(self.size as usize);
        c.u16("numCells", 0, self.cells.len() as u16)?;
        c.u16("cellBankAttr", 2, self.cell_bank_attr)?;
        c.u32("pCellDataArrayHead", 4, self.cells_offset)?;
        c.u32("mappingMode", 8, self.mapping.to_u32())?;
        c.u32(
            "pVramTransferData",
            12,
            self.vram_transfer.as_ref().map_or(0, |v| v.offset),
        )?;
        c.u32("pStringBank", 16, self.string_bank)?;
        c.u32(
            "pExtendedData",
            20,
            self.extended.as_ref().map_or(0, |e| e.0),
        )?;
        let size = self.cell_size();
        let oam_area = self.oam_area()?;
        for (i, cell) in self.cells.iter().enumerate() {
            let e = elem("cell", self.cells_offset as usize, i, size)?;
            c.u16("numOAMAttrs", e, cell.oams.len() as u16)?;
            c.u16("cellAttr", e + 2, cell.cell_attr)?;
            c.u32("pOamAttrArray", e + 4, cell.oam_offset)?;
            if size == 16 {
                let b = cell.bounds.ok_or(Error::Invalid {
                    what: "cell without bounding rect in a bank with bounding rects",
                    value: i as u32,
                })?;
                c.u16("maxX", e + 8, b.max_x as u16)?;
                c.u16("maxY", e + 10, b.max_y as u16)?;
                c.u16("minX", e + 12, b.min_x as u16)?;
                c.u16("minY", e + 14, b.min_y as u16)?;
            }
            let o = at("OAM array", oam_area, cell.oam_offset)?;
            for (j, a) in cell.oams.iter().enumerate() {
                c.put(
                    "OAM attribute",
                    elem("OAM attribute", o, j, 6)?,
                    &a.to_bytes(),
                )?;
            }
        }
        if let Some(v) = &self.vram_transfer {
            if v.cells.len() != self.cells.len() {
                return Err(Error::Invalid {
                    what: "VRAM transfer entry count",
                    value: v.cells.len() as u32,
                });
            }
            let p = v.offset as usize;
            c.u32("szByteMax", p, v.max_bytes)?;
            c.u32("pCellTransferDataArray", p + 4, v.array_offset)?;
            let a = at("cell transfer array", p, v.array_offset)?;
            for (i, t) in v.cells.iter().enumerate() {
                let e = elem("cell transfer data", a, i, 8)?;
                c.u32("srcDataOffset", e, t.src_offset)?;
                if v.last_size_cut && i + 1 == v.cells.len() {
                    let low = u16::try_from(t.size).map_err(|_| Error::Invalid {
                        what: "cut szByte",
                        value: t.size,
                    })?;
                    c.u16("szByte", e + 4, low)?;
                } else {
                    c.u32("szByte", e + 4, t.size)?;
                }
            }
        }
        if let Some((o, b)) = &self.extended {
            b.write(&mut c, *o as usize)?;
        }
        c.gaps(&self.gaps)?;
        Ok(c.into_bytes())
    }
}
