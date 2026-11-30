//! NITRO-CHARACTER data files: the editor's own save formats, which `g2dcvtr` turns into
//! the runtime NCGR/NCLR/NSCR/NCER/NMCR files.
//!
//! | Extension | FormatID | Contents | Spec chapter |
//! |---|---|---|---|
//! | `.ncg` | `NCCG` | character data | 4 |
//! | `.ncl` | `NCCL` | color palettes | 5 |
//! | `.nsc` | `NCSC` | screen | 6 |
//! | `.nce` | `NCOB` | OBJ, cells, cell animation | 7 |
//! | `.nmc` | `NCMC` | multicells, multicell animation | 8 |
//!
//! Source: *NITRO-CHARACTER Data File Format Specifications* 1.0.6 (NTR-06-0153-001-A5,
//! 2005-09-13, shipped with NITRO-CHARACTER 1.52) and 1.0.7 (NTR-06-0153-001-B,
//! 2006-06-26, shipped with 1.55). Every block a chapter lists is parsed into a typed
//! structure; the allowed block kinds per file are the chapter's element structure.
//! Block order is kept as stored.
//!
//! Corpus-derived (not stated in the tables, true for every corpus and SDK sample file):
//! - `ATTR` and 8-bit `SCRN` data are zero-padded to 4 bytes; `CLRF` holds
//!   `ceil(w*h/8)` bytes rounded up to 4.
//! - Dimensions in `CHAR`, `ATTR`, `SCRN`, `CLRF` and `ESCR` are in characters.
//! - `CCMT` in nce files counts either cells or cell animations (both occur).
#[allow(unused_imports)]
use crate::prelude::*;

pub mod blocks;


use nds_g2d::{G2dError, RawBlock, Result};
use nds_nitro::Signature;

pub use blocks::*;

use crate::framing::{field, parse_blocks, parse_blocks_cut, write_blocks, Frame};

/// The five NITRO-CHARACTER data file types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NcKind {
    /// `NCCG` (`.ncg`).
    Character,
    /// `NCCL` (`.ncl`).
    Palette,
    /// `NCSC` (`.nsc`).
    Screen,
    /// `NCOB` (`.nce`).
    Cell,
    /// `NCMC` (`.nmc`).
    MultiCell,
}

impl NcKind {
    pub fn from_signature(s: &[u8; 4]) -> Option<Self> {
        match s {
            b"NCCG" => Some(Self::Character),
            b"NCCL" => Some(Self::Palette),
            b"NCSC" => Some(Self::Screen),
            b"NCOB" => Some(Self::Cell),
            b"NCMC" => Some(Self::MultiCell),
            _ => None,
        }
    }

    pub fn signature(self) -> [u8; 4] {
        match self {
            Self::Character => *b"NCCG",
            Self::Palette => *b"NCCL",
            Self::Screen => *b"NCSC",
            Self::Cell => *b"NCOB",
            Self::MultiCell => *b"NCMC",
        }
    }

    /// File extension used by NITRO-CHARACTER.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Character => "ncg",
            Self::Palette => "ncl",
            Self::Screen => "nsc",
            Self::Cell => "nce",
            Self::MultiCell => "nmc",
        }
    }

    /// Block kinds the chapter's element structure lists.
    fn allowed(self) -> &'static [&'static [u8; 4]] {
        match self {
            Self::Character => &[b"CHAR", b"ATTR", b"LINK", b"CMNT", b"EXTR"],
            Self::Palette => &[b"PALT", b"CMNT", b"EXTR"],
            Self::Screen => &[
                b"SCRN", b"CLRF", b"CLRC", b"GRID", b"ESCR", b"LINK", b"CMNT", b"EXTR",
            ],
            Self::Cell => &[
                b"CELL", b"CNUM", b"GRP ", b"ANIM", b"ACTL", b"MODE", b"CHAR", b"LINK", b"LABL",
                b"CMNT", b"CCMT", b"ECMT", b"FCMT", b"CLBL", b"EXTR",
            ],
            Self::MultiCell => &[
                b"MCEL", b"CCTL", b"GRP ", b"ANIM", b"ACTL", b"LINK", b"LABL", b"CMNT", b"CCMT",
                b"ECMT", b"FCMT", b"CLBL", b"EXTR",
            ],
        }
    }

    /// Blocks whose "output condition" is "1 is always output".
    fn required(self) -> &'static [&'static [u8; 4]] {
        match self {
            Self::Character => &[b"CHAR", b"ATTR", b"LINK"],
            Self::Palette => &[b"PALT"],
            // GRID is 1.02 only; ESCR has been output since 0.5.5.
            Self::Screen => &[b"SCRN", b"CLRF", b"CLRC", b"ESCR", b"LINK"],
            Self::Cell => &[
                b"CELL", b"CNUM", b"GRP ", b"ACTL", b"MODE", b"LINK", b"LABL",
            ],
            Self::MultiCell => &[b"MCEL", b"CCTL", b"GRP ", b"ACTL", b"LINK", b"LABL"],
        }
    }

    /// The data block a file of this kind cannot do without, even in the stripped form
    /// [`NcFile::parse_lenient`] accepts.
    fn primary(self) -> &'static [u8; 4] {
        match self {
            Self::Character => b"CHAR",
            Self::Palette => b"PALT",
            Self::Screen => b"SCRN",
            Self::Cell => b"CELL",
            Self::MultiCell => b"MCEL",
        }
    }
}

/// A typed NITRO-CHARACTER data block.
#[derive(Debug, Clone, PartialEq)]
pub enum NcBlock {
    /// ncg `CHAR` (Table 4-2).
    Char(CharBlock),
    /// ncg `ATTR` (Table 4-3).
    Attr(AttrBlock),
    /// ncl `PALT` (Table 5-2).
    Palt(PaltBlock),
    /// nsc `SCRN` (Table 6-2).
    Scrn(ScrnBlock),
    /// nsc `CLRF` (Table 6-3).
    Clrf(ClrfBlock),
    /// nsc `CLRC` (Table 6-4): the clear code.
    Clrc(u32),
    /// nsc `GRID` (Table 6-5).
    Grid(GridBlock),
    /// nsc `ESCR` (Table 6-6).
    Escr(EscrBlock),
    /// nce `CELL` (Table 7-2).
    Cell(CellBlock),
    /// nce `CNUM` (Table 7-3).
    Cnum(NestedU32),
    /// nce/nmc `GRP ` (Tables 7-4, 8-4).
    Grp(NestedU32),
    /// nce/nmc `ANIM` (Tables 7-5, 8-5).
    Anim(AnimBlock),
    /// nce/nmc `ACTL` (Tables 7-6, 8-6).
    Actl(ActlBlock),
    /// nce `MODE` (Table 7-7).
    Mode(ModeBlock),
    /// nce `CHAR` for 1D mapping (Table 7-8).
    Char1d(Char1dBlock),
    /// nmc `MCEL` (Table 8-2).
    Mcel(McelBlock),
    /// nmc `CCTL` (Table 8-3).
    Cctl(CctlBlock),
    /// `LABL` (Tables 7-10, 8-8).
    Labl(LabelBlock),
    /// `LINK`: the referenced file name.
    Link(TextBlock),
    /// `CMNT`: the file comment.
    Cmnt(TextBlock),
    /// `CCMT` (Tables 7-12, 8-10).
    Ccmt(CommentList),
    /// `ECMT` (Tables 7-13, 8-11).
    Ecmt(CommentList),
    /// `FCMT` (Tables 7-14, 8-12).
    Fcmt(FrameCommentList),
    /// `CLBL` (Tables 7-15, 8-13).
    Clbl(ColorLabels),
    /// `EXTR`: developer extension data, no layout ("NITRO-CHARACTER has no special use
    /// for this").
    Extr(Vec<u8>),
}

impl NcBlock {
    /// The stored block type.
    pub fn kind(&self) -> [u8; 4] {
        match self {
            Self::Char(_) | Self::Char1d(_) => *b"CHAR",
            Self::Attr(_) => *b"ATTR",
            Self::Palt(_) => *b"PALT",
            Self::Scrn(_) => *b"SCRN",
            Self::Clrf(_) => *b"CLRF",
            Self::Clrc(_) => *b"CLRC",
            Self::Grid(_) => *b"GRID",
            Self::Escr(_) => *b"ESCR",
            Self::Cell(_) => *b"CELL",
            Self::Cnum(_) => *b"CNUM",
            Self::Grp(_) => *b"GRP ",
            Self::Anim(_) => *b"ANIM",
            Self::Actl(_) => *b"ACTL",
            Self::Mode(_) => *b"MODE",
            Self::Mcel(_) => *b"MCEL",
            Self::Cctl(_) => *b"CCTL",
            Self::Labl(_) => *b"LABL",
            Self::Link(_) => *b"LINK",
            Self::Cmnt(_) => *b"CMNT",
            Self::Ccmt(_) => *b"CCMT",
            Self::Ecmt(_) => *b"ECMT",
            Self::Fcmt(_) => *b"FCMT",
            Self::Clbl(_) => *b"CLBL",
            Self::Extr(_) => *b"EXTR",
        }
    }

    fn parse(kind: NcKind, b: &RawBlock) -> Result<Self> {
        let p = &b.payload[..];
        Ok(match (&b.kind.0, kind) {
            (b"CHAR", NcKind::Character) => Self::Char(CharBlock::parse(p)?),
            (b"CHAR", _) => Self::Char1d(Char1dBlock::parse(p)?),
            (b"ATTR", _) => Self::Attr(AttrBlock::parse(p)?),
            (b"PALT", _) => Self::Palt(PaltBlock::parse(p)?),
            (b"SCRN", _) => Self::Scrn(ScrnBlock::parse(p)?),
            (b"CLRF", _) => Self::Clrf(ClrfBlock::parse(p)?),
            (b"CLRC", _) => Self::Clrc(parse_u32_block(p, "CLRC")?),
            (b"GRID", _) => Self::Grid(GridBlock::parse(p)?),
            (b"ESCR", _) => Self::Escr(EscrBlock::parse(p)?),
            (b"CELL", _) => Self::Cell(CellBlock::parse(p)?),
            (b"CNUM", _) => Self::Cnum(NestedU32::parse(p, "CNUM")?),
            (b"GRP ", _) => Self::Grp(NestedU32::parse(p, "GRP")?),
            (b"ANIM", _) => Self::Anim(AnimBlock::parse(p)?),
            (b"ACTL", _) => Self::Actl(ActlBlock::parse(p)?),
            (b"MODE", _) => Self::Mode(ModeBlock::parse(p)?),
            (b"MCEL", _) => Self::Mcel(McelBlock::parse(p)?),
            (b"CCTL", _) => Self::Cctl(CctlBlock::parse(p)?),
            (b"LABL", _) => Self::Labl(LabelBlock::parse(p)?),
            (b"LINK", _) => {
                // "continues until 0x00 (the end character)". Corpus-derived exception:
                // a name whose length is a multiple of 4 fills the block exactly and the
                // tool wrote no terminator. Runtime loaders seen in our decompiles read
                // the screen data at a fixed file offset and never open this block, so
                // the name is kept as stored ([`TextBlock`] with empty padding).
                if !p.contains(&0) && !unterminated_link_name(p) {
                    return Err(field("LINK FileName terminator", p.len() as u64));
                }
                Self::Link(TextBlock::parse(p))
            }
            (b"CMNT", _) => Self::Cmnt(TextBlock::parse(p)),
            (b"CCMT", _) => Self::Ccmt(CommentList::parse(p, "CCMT")?),
            (b"ECMT", _) => Self::Ecmt(CommentList::parse(p, "ECMT")?),
            (b"FCMT", _) => Self::Fcmt(FrameCommentList::parse(p)?),
            (b"CLBL", _) => Self::Clbl(ColorLabels::parse(p)?),
            (b"EXTR", _) => Self::Extr(p.to_vec()),
            _ => return Err(G2dError::Signature(b.kind)),
        })
    }

    fn write(&self) -> Vec<u8> {
        match self {
            Self::Char(b) => b.write(),
            Self::Attr(b) => b.write(),
            Self::Palt(b) => b.write(),
            Self::Scrn(b) => b.write(),
            Self::Clrf(b) => b.write(),
            Self::Clrc(v) => v.to_le_bytes().to_vec(),
            Self::Grid(b) => b.write(),
            Self::Escr(b) => b.write(),
            Self::Cell(b) => b.write(),
            Self::Cnum(b) | Self::Grp(b) => b.write(),
            Self::Anim(b) => b.write(),
            Self::Actl(b) => b.write(),
            Self::Mode(b) => b.write(),
            Self::Char1d(b) => b.write(),
            Self::Mcel(b) => b.write(),
            Self::Cctl(b) => b.write(),
            Self::Labl(b) => b.write(),
            Self::Link(b) | Self::Cmnt(b) => b.write(),
            Self::Ccmt(b) | Self::Ecmt(b) => b.write(),
            Self::Fcmt(b) => b.write(),
            Self::Clbl(b) => b.write(),
            Self::Extr(b) => b.clone(),
        }
    }
}

/// A NITRO-CHARACTER data file.
#[derive(Debug, Clone, PartialEq)]
pub struct NcFile {
    pub kind: NcKind,
    pub frame: Frame,
    /// Blocks in stored order.
    pub blocks: Vec<NcBlock>,
}

macro_rules! first {
    ($self:ident, $pat:path) => {
        $self.blocks.iter().find_map(|b| match b {
            $pat(x) => Some(x),
            _ => None,
        })
    };
}

impl NcFile {
    /// Parse any of the five file types. Strict: every block the chapter marks "always
    /// output" must be present.
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::parse_inner(data, false)
    }

    /// [`NcFile::parse`], also accepting the *stripped* form found in shipped data: files
    /// that keep only their data blocks (an `NCCG` with `CHAR` alone, an `NCSC` with
    /// `SCRN` alone, an `NCOB` with `CELL` and `CHAR`) and leave out the editor's other
    /// always-output blocks. The kind's data block (`CHAR`, `PALT`, `SCRN`, `CELL`,
    /// `MCEL`) is still required; [`NcFile::missing_required`] lists what is absent. The
    /// blocks present are parsed and written back exactly as in the strict reading. A
    /// file cut after its last stored block (see [`crate::parse_blocks_cut`]) is
    /// accepted too.
    /// (Corpus-derived: no NITRO-CHARACTER version writes this form.)
    pub fn parse_lenient(data: &[u8]) -> Result<Self> {
        Self::parse_inner(data, true)
    }

    /// Always-output blocks (per the chapter) that this file does not have: empty for
    /// every file [`NcFile::parse`] accepts.
    pub fn missing_required(&self) -> Vec<&'static str> {
        self.kind
            .required()
            .iter()
            .filter(|r| !self.blocks.iter().any(|b| b.kind() == ***r))
            .map(|r| block_name(r))
            .collect()
    }

    fn parse_inner(data: &[u8], stripped: bool) -> Result<Self> {
        let (frame, raw) = if stripped {
            parse_blocks_cut(data)?
        } else {
            parse_blocks(data)?
        };
        let kind = NcKind::from_signature(&frame.signature.0)
            .ok_or(G2dError::Signature(frame.signature))?;
        // §3.2: HeaderSize "is always 16"; §3.3: block sizes are multiples of 4.
        if !frame.header_extension.is_empty() {
            return Err(field(
                "HeaderSize",
                16 + frame.header_extension.len() as u64,
            ));
        }
        if frame.byte_order != nds_nitro::BYTE_ORDER_LITTLE {
            return Err(field("ByteOrderMark", frame.byte_order as u64));
        }
        if frame.version >> 8 != 1 {
            return Err(field("FormatVersion", frame.version as u64));
        }
        let allowed = kind.allowed();
        let mut seen = HashSet::new();
        let mut blocks = Vec::with_capacity(raw.len());
        for b in &raw {
            if (b.payload.len() + 8) % 4 != 0 {
                return Err(field("BlockSize", b.payload.len() as u64 + 8));
            }
            if !allowed.iter().any(|k| **k == b.kind.0) {
                return Err(G2dError::Signature(b.kind));
            }
            if !seen.insert(b.kind.0) {
                return Err(G2dError::DuplicateBlock(block_name(&b.kind.0)));
            }
            blocks.push(NcBlock::parse(kind, b)?);
        }
        for r in kind.required() {
            if !seen.contains(*r) && (!stripped || *r == kind.primary()) {
                return Err(G2dError::MissingBlock(block_name(r)));
            }
        }
        let f = Self {
            kind,
            frame,
            blocks,
        };
        f.check()?;
        Ok(f)
    }

    /// Write the file back.
    pub fn to_bytes(&self) -> Vec<u8> {
        let blocks: Vec<(Signature, Vec<u8>)> = self
            .blocks
            .iter()
            .map(|b| (Signature(b.kind()), b.write()))
            .collect();
        write_blocks(&self.frame, &blocks)
    }

    /// Cross-block consistency the chapters imply (counts and dimensions that must agree).
    fn check(&self) -> Result<()> {
        match self.kind {
            NcKind::Character => {
                let (c, a) = (self.char_block(), self.attr());
                if let (Some(c), Some(a)) = (c, a) {
                    if (c.width, c.height) != (a.width, a.height) {
                        return Err(field("ATTR dimensions", a.width as u64));
                    }
                }
            }
            NcKind::Screen => {
                let s = self.screen().ok_or(G2dError::MissingBlock("SCRN"))?;
                if let Some(e) = self.extended_screen() {
                    if (e.width, e.height) != (s.width, s.height) {
                        return Err(field("ESCR dimensions", e.width as u64));
                    }
                }
                if let Some(c) = self.clear_flags() {
                    if (c.width, c.height) != (s.width, s.height) {
                        return Err(field("CLRF dimensions", c.width as u64));
                    }
                }
            }
            NcKind::Cell => {
                let cells = self.cells().ok_or(G2dError::MissingBlock("CELL"))?;
                let shape: Vec<usize> = cells.cells.iter().map(Vec::len).collect();
                for (b, what) in [
                    (first!(self, NcBlock::Cnum), "CNUM shape"),
                    (first!(self, NcBlock::Grp), "GRP shape"),
                ] {
                    if let Some(b) = b {
                        if b.shape() != shape {
                            return Err(field(what, b.groups.len() as u64));
                        }
                    }
                }
                self.check_anims()?;
            }
            NcKind::MultiCell => {
                let m = first!(self, NcBlock::Mcel).ok_or(G2dError::MissingBlock("MCEL"))?;
                let shape: Vec<usize> = m.multicells.iter().map(Vec::len).collect();
                if let Some(c) = first!(self, NcBlock::Cctl) {
                    let s: Vec<usize> = c.multicells.iter().map(Vec::len).collect();
                    if s != shape {
                        return Err(field("CCTL shape", s.len() as u64));
                    }
                }
                if let Some(g) = first!(self, NcBlock::Grp) {
                    if g.shape() != shape {
                        return Err(field("GRP shape", g.groups.len() as u64));
                    }
                }
                self.check_anims()?;
            }
            NcKind::Palette => {}
        }
        Ok(())
    }

    fn check_anims(&self) -> Result<()> {
        let n = self.animations().map_or(0, |a| a.animations.len());
        if let Some(c) = self.anim_controls() {
            if c.controls.len() != n {
                return Err(field("ACTL count", c.controls.len() as u64));
            }
        }
        if let Some(l) = self.labels() {
            if l.labels.len() != n {
                return Err(field("LABL count", l.labels.len() as u64));
            }
        }
        Ok(())
    }

    /// ncg `CHAR`.
    pub fn char_block(&self) -> Option<&CharBlock> {
        first!(self, NcBlock::Char)
    }
    /// ncg `ATTR`.
    pub fn attr(&self) -> Option<&AttrBlock> {
        first!(self, NcBlock::Attr)
    }
    /// ncl `PALT`.
    pub fn palette(&self) -> Option<&PaltBlock> {
        first!(self, NcBlock::Palt)
    }
    /// nsc `SCRN`.
    pub fn screen(&self) -> Option<&ScrnBlock> {
        first!(self, NcBlock::Scrn)
    }
    /// nsc `ESCR`.
    pub fn extended_screen(&self) -> Option<&EscrBlock> {
        first!(self, NcBlock::Escr)
    }
    /// nsc `CLRF`.
    pub fn clear_flags(&self) -> Option<&ClrfBlock> {
        first!(self, NcBlock::Clrf)
    }
    /// nsc `GRID`.
    pub fn grid(&self) -> Option<&GridBlock> {
        first!(self, NcBlock::Grid)
    }
    /// nce `CELL`.
    pub fn cells(&self) -> Option<&CellBlock> {
        first!(self, NcBlock::Cell)
    }
    /// nce `MODE`.
    pub fn mode(&self) -> Option<&ModeBlock> {
        first!(self, NcBlock::Mode)
    }
    /// nce `CHAR` (1D mapping).
    pub fn char_1d(&self) -> Option<&Char1dBlock> {
        first!(self, NcBlock::Char1d)
    }
    /// nmc `MCEL`.
    pub fn multicells(&self) -> Option<&McelBlock> {
        first!(self, NcBlock::Mcel)
    }
    /// nmc `CCTL`.
    pub fn node_controls(&self) -> Option<&CctlBlock> {
        first!(self, NcBlock::Cctl)
    }
    /// `GRP `.
    pub fn groups(&self) -> Option<&NestedU32> {
        first!(self, NcBlock::Grp)
    }
    /// `ANIM`.
    pub fn animations(&self) -> Option<&AnimBlock> {
        first!(self, NcBlock::Anim)
    }
    /// `ACTL`.
    pub fn anim_controls(&self) -> Option<&ActlBlock> {
        first!(self, NcBlock::Actl)
    }
    /// `LABL`.
    pub fn labels(&self) -> Option<&LabelBlock> {
        first!(self, NcBlock::Labl)
    }
    /// `LINK`: the file this one references (ncg→ncl, nsc→ncg, nce→ncg, nmc→nce).
    pub fn link(&self) -> Option<&TextBlock> {
        first!(self, NcBlock::Link)
    }
    /// `CMNT`.
    pub fn comment(&self) -> Option<&TextBlock> {
        first!(self, NcBlock::Cmnt)
    }
    /// `CLBL`.
    pub fn color_labels(&self) -> Option<&ColorLabels> {
        first!(self, NcBlock::Clbl)
    }
}

fn block_name(k: &[u8; 4]) -> &'static str {
    match k {
        b"CHAR" => "CHAR",
        b"ATTR" => "ATTR",
        b"PALT" => "PALT",
        b"SCRN" => "SCRN",
        b"CLRF" => "CLRF",
        b"CLRC" => "CLRC",
        b"GRID" => "GRID",
        b"ESCR" => "ESCR",
        b"CELL" => "CELL",
        b"CNUM" => "CNUM",
        b"GRP " => "GRP",
        b"ANIM" => "ANIM",
        b"ACTL" => "ACTL",
        b"MODE" => "MODE",
        b"MCEL" => "MCEL",
        b"CCTL" => "CCTL",
        b"LABL" => "LABL",
        b"LINK" => "LINK",
        b"CMNT" => "CMNT",
        b"CCMT" => "CCMT",
        b"ECMT" => "ECMT",
        b"FCMT" => "FCMT",
        b"CLBL" => "CLBL",
        b"EXTR" => "EXTR",
        _ => "?",
    }
}

/// A `LINK` name with no terminator that exactly fills its 4-byte-aligned block:
/// printable ASCII, length a multiple of 4. An empty block (no name at all) also occurs.
fn unterminated_link_name(p: &[u8]) -> bool {
    p.len().is_multiple_of(4) && p.iter().all(|c| (0x20..0x7F).contains(c))
}
