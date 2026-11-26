//! NANR / NMAR animation bank block `ABNK` (BinaryFormat chapter 4; `g2d_Anim_data.h`).
//!
//! `NNSG2dAnimBankData` (24 bytes) points at the sequence array, the frame array and the
//! animation result ("content") area, all relative to the bank. A sequence's
//! `pAnmFrameArray` is relative to the frame array head and a frame's `pContent` to the
//! content area. Content records are `NNSG2dAnimData` (index), `NNSG2dAnimDataSRT` or
//! `NNSG2dAnimDataT`, chosen per sequence by the low 16 bits of `animType`; each
//! sequence's content run ends 4-byte aligned. Frames may share content records.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::layout::{align4, at, elem, Canvas, Gap, Reader};
use crate::userex::{check_count, UserExBlock};
use crate::{Bank, Error, Result};

/// `NNSG2dAnimationType` (high 16 bits of `animType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimType {
    Cell,
    MultiCell,
}

/// `NNSG2dAnimationElement` (low 16 bits of `animType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimElement {
    Index,
    IndexSrt,
    IndexT,
}

impl AnimElement {
    /// Size of one content record.
    pub fn record_size(self) -> usize {
        match self {
            Self::Index => 2,
            Self::IndexSrt => 16,
            Self::IndexT => 8,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Index => "index",
            Self::IndexSrt => "index_srt",
            Self::IndexT => "index_t",
        }
    }
}

/// `NNSG2dAnimationPlayMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayMode {
    /// One-shot forward.
    Forward,
    /// Repeat forward.
    ForwardLoop,
    /// One-shot forward then backward.
    Reverse,
    /// Repeat forward then backward.
    ReverseLoop,
}

impl PlayMode {
    pub fn from_u32(v: u32) -> Result<Self> {
        Ok(match v {
            1 => Self::Forward,
            2 => Self::ForwardLoop,
            3 => Self::Reverse,
            4 => Self::ReverseLoop,
            _ => {
                return Err(Error::Invalid {
                    what: "playMode",
                    value: v,
                })
            }
        })
    }
    pub fn to_u32(self) -> u32 {
        self as u32 + 1
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Forward => "forward",
            Self::ForwardLoop => "forward_loop",
            Self::Reverse => "reverse",
            Self::ReverseLoop => "reverse_loop",
        }
    }
}

/// `NNSG2dAnimDataSRT`: `sx`/`sy` are `fx32` (1.19.12 fixed point); `rotZ` is a
/// 16-bit angle (65536 = one turn).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Srt {
    pub index: u16,
    pub rot_z: u16,
    pub sx: i32,
    pub sy: i32,
    pub px: i16,
    pub py: i16,
}

/// One animation result record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameContent {
    /// `NNSG2dAnimData`: cell (or multi-cell) index.
    Index(u16),
    /// `NNSG2dAnimDataSRT`.
    Srt(Srt),
    /// `NNSG2dAnimDataT`.
    T {
        index: u16,
        pad: u16,
        px: i16,
        py: i16,
    },
}

impl FrameContent {
    pub fn index(&self) -> u16 {
        match *self {
            Self::Index(i) => i,
            Self::Srt(s) => s.index,
            Self::T { index, .. } => index,
        }
    }

    /// Translation (`px`, `py`), zero for index-only records.
    pub fn translation(&self) -> (i16, i16) {
        match *self {
            Self::Index(_) => (0, 0),
            Self::Srt(s) => (s.px, s.py),
            Self::T { px, py, .. } => (px, py),
        }
    }

    fn element(&self) -> AnimElement {
        match self {
            Self::Index(_) => AnimElement::Index,
            Self::Srt(_) => AnimElement::IndexSrt,
            Self::T { .. } => AnimElement::IndexT,
        }
    }

    fn to_bytes(self) -> Vec<u8> {
        let mut b = Vec::with_capacity(16);
        match self {
            Self::Index(i) => b.extend_from_slice(&i.to_le_bytes()),
            Self::Srt(s) => {
                b.extend_from_slice(&s.index.to_le_bytes());
                b.extend_from_slice(&s.rot_z.to_le_bytes());
                b.extend_from_slice(&s.sx.to_le_bytes());
                b.extend_from_slice(&s.sy.to_le_bytes());
                b.extend_from_slice(&s.px.to_le_bytes());
                b.extend_from_slice(&s.py.to_le_bytes());
            }
            Self::T { index, pad, px, py } => {
                b.extend_from_slice(&index.to_le_bytes());
                b.extend_from_slice(&pad.to_le_bytes());
                b.extend_from_slice(&px.to_le_bytes());
                b.extend_from_slice(&py.to_le_bytes());
            }
        }
        b
    }
}

/// `NNSG2dAnimFrameData` with its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimFrame {
    /// `pContent`, relative to the content area.
    pub content_offset: u32,
    /// Display time in video frames.
    pub frames: u16,
    /// `pad16` as stored (normally `0xBEEF`).
    pub pad16: u16,
    pub content: FrameContent,
}

/// `NNSG2dAnimSequenceData` with its frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimSequence {
    pub loop_start: u16,
    pub anim_type: AnimType,
    pub element: AnimElement,
    pub play_mode: PlayMode,
    /// `pAnmFrameArray`, relative to the frame array head.
    pub frames_offset: u32,
    pub frames: Vec<AnimFrame>,
}

impl AnimSequence {
    /// Total length in video frames (`NNS_G2dCalcAnimSequenceTotalVideoFrames`).
    pub fn total_video_frames(&self) -> u32 {
        self.frames.iter().map(|f| f.frames as u32).sum()
    }
}

/// `NNSG2dAnimBankData`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimBank {
    /// `numTotalFrames`: length of the frame array.
    pub num_total_frames: u16,
    /// `pSequenceArrayHead`.
    pub sequences_offset: u32,
    /// `pFrameArrayHead`.
    pub frames_offset: u32,
    /// `pAnimContents`.
    pub contents_offset: u32,
    /// `pStringBank` as stored.
    pub string_bank: u32,
    /// `pExtendedData` and the block there.
    pub extended: Option<(u32, UserExBlock)>,
    pub sequences: Vec<AnimSequence>,
    pub gaps: Vec<Gap>,
    pub size: u32,
}

const HEADER: usize = 24;

impl AnimBank {
    pub(crate) fn check_type(&self, t: AnimType) -> Result<()> {
        for s in &self.sequences {
            if s.anim_type != t {
                return Err(Error::Invalid {
                    what: "animType for this file signature",
                    value: s.anim_type as u32 + 1,
                });
            }
        }
        Ok(())
    }

    /// Recompute offsets in converter order: sequences, frames, then each sequence's
    /// content run (records identical to any earlier record shared) padded to 4 with
    /// `0xCC`, then extension data. Gaps are replaced by that padding.
    pub fn relayout(&mut self) {
        self.sequences_offset = HEADER as u32;
        self.frames_offset = (HEADER + 16 * self.sequences.len()) as u32;
        let mut fi = 0usize;
        for s in &mut self.sequences {
            s.frames_offset = (8 * fi) as u32;
            fi += s.frames.len();
        }
        self.num_total_frames = fi as u16;
        self.contents_offset = self.frames_offset + 8 * fi as u32;
        let mut p = 0usize;
        let mut gaps = Vec::new();
        let mut seen: Vec<(FrameContent, u32)> = Vec::new();
        for s in &mut self.sequences {
            for f in &mut s.frames {
                if let Some((_, o)) = seen.iter().find(|(c, _)| *c == f.content) {
                    f.content_offset = *o;
                } else {
                    f.content_offset = p as u32;
                    seen.push((f.content, p as u32));
                    p += f.content.element().record_size();
                }
            }
            let a = align4(p);
            if a > p {
                gaps.push(Gap {
                    offset: self.contents_offset + p as u32,
                    bytes: vec![0xCC; a - p],
                });
            }
            p = a;
        }
        let mut end = self.contents_offset as usize + p;
        if let Some((o, b)) = &mut self.extended {
            *o = end as u32;
            end += b.relayout();
        }
        self.gaps = gaps;
        self.size = end as u32;
    }
}

fn read_content(r: &mut Reader, e: AnimElement, at: usize) -> Result<FrameContent> {
    Ok(match e {
        AnimElement::Index => FrameContent::Index(r.u16("NNSG2dAnimData", at)?),
        AnimElement::IndexSrt => FrameContent::Srt(Srt {
            index: r.u16("SRT index", at)?,
            rot_z: r.u16("SRT rotZ", at + 2)?,
            sx: r.i32("SRT sx", at + 4)?,
            sy: r.i32("SRT sy", at + 8)?,
            px: r.i16("SRT px", at + 12)?,
            py: r.i16("SRT py", at + 14)?,
        }),
        AnimElement::IndexT => FrameContent::T {
            index: r.u16("T index", at)?,
            pad: r.u16("T pad_", at + 2)?,
            px: r.i16("T px", at + 4)?,
            py: r.i16("T py", at + 6)?,
        },
    })
}

impl Bank for AnimBank {
    const BLOCK: [u8; 4] = *b"ABNK";

    fn parse_payload(p: &[u8]) -> Result<Self> {
        let mut r = Reader::new(p);
        let n = r.u16("numSequences", 0)? as usize;
        let num_total_frames = r.u16("numTotalFrames", 2)?;
        let sequences_offset = r.u32("pSequenceArrayHead", 4)?;
        let frames_offset = r.u32("pFrameArrayHead", 8)?;
        let contents_offset = r.u32("pAnimContents", 12)?;
        let string_bank = r.u32("pStringBank", 16)?;
        let p_ext = r.u32("pExtendedData", 20)?;
        check_count("numSequences", n)?;
        let mut sequences = Vec::with_capacity(n);
        for i in 0..n {
            let s = elem("sequence", sequences_offset as usize, i, 16)?;
            let nf = r.u16("numFrames", s)? as usize;
            let loop_start = r.u16("loopStartFrameIdx", s + 2)?;
            let t = r.u32("animType", s + 4)?;
            let anim_type = match t >> 16 {
                1 => AnimType::Cell,
                2 => AnimType::MultiCell,
                _ => {
                    return Err(Error::Invalid {
                        what: "animType (type)",
                        value: t,
                    })
                }
            };
            let element = match t & 0xFFFF {
                0 => AnimElement::Index,
                1 => AnimElement::IndexSrt,
                2 => AnimElement::IndexT,
                _ => {
                    return Err(Error::Invalid {
                        what: "animType (element)",
                        value: t,
                    })
                }
            };
            let play_mode = PlayMode::from_u32(r.u32("playMode", s + 8)?)?;
            let seq_frames = r.u32("pAnmFrameArray", s + 12)?;
            if seq_frames % 8 != 0 || (seq_frames / 8) as usize + nf > num_total_frames as usize {
                return Err(Error::Invalid {
                    what: "pAnmFrameArray outside the frame array",
                    value: seq_frames,
                });
            }
            if nf > 0 && loop_start as usize >= nf {
                return Err(Error::Invalid {
                    what: "loopStartFrameIdx",
                    value: loop_start as u32,
                });
            }
            let fa = at("frame array", frames_offset as usize, seq_frames)?;
            let mut frames = Vec::with_capacity(nf);
            for j in 0..nf {
                let f = elem("frame", fa, j, 8)?;
                let content_offset = r.u32("pContent", f)?;
                let frames_n = r.u16("frames", f + 4)?;
                let pad16 = r.u16("pad16", f + 6)?;
                let c = at("content", contents_offset as usize, content_offset)?;
                let content = read_content(&mut r, element, c)?;
                frames.push(AnimFrame {
                    content_offset,
                    frames: frames_n,
                    pad16,
                    content,
                });
            }
            sequences.push(AnimSequence {
                loop_start,
                anim_type,
                element,
                play_mode,
                frames_offset: seq_frames,
                frames,
            });
        }
        let extended = if p_ext != 0 {
            Some((p_ext, UserExBlock::parse(&mut r, p_ext as usize)?))
        } else {
            None
        };
        Ok(Self {
            num_total_frames,
            sequences_offset,
            frames_offset,
            contents_offset,
            string_bank,
            extended,
            sequences,
            gaps: r.gaps(),
            size: p.len() as u32,
        })
    }

    fn to_payload(&self) -> Result<Vec<u8>> {
        let mut c = Canvas::new(self.size as usize);
        c.u16("numSequences", 0, self.sequences.len() as u16)?;
        c.u16("numTotalFrames", 2, self.num_total_frames)?;
        c.u32("pSequenceArrayHead", 4, self.sequences_offset)?;
        c.u32("pFrameArrayHead", 8, self.frames_offset)?;
        c.u32("pAnimContents", 12, self.contents_offset)?;
        c.u32("pStringBank", 16, self.string_bank)?;
        c.u32(
            "pExtendedData",
            20,
            self.extended.as_ref().map_or(0, |e| e.0),
        )?;
        for (i, s) in self.sequences.iter().enumerate() {
            let e = elem("sequence", self.sequences_offset as usize, i, 16)?;
            c.u16("numFrames", e, s.frames.len() as u16)?;
            c.u16("loopStartFrameIdx", e + 2, s.loop_start)?;
            let t = ((s.anim_type as u32 + 1) << 16) | s.element as u32;
            c.u32("animType", e + 4, t)?;
            c.u32("playMode", e + 8, s.play_mode.to_u32())?;
            c.u32("pAnmFrameArray", e + 12, s.frames_offset)?;
            let fa = at("frame array", self.frames_offset as usize, s.frames_offset)?;
            for (j, f) in s.frames.iter().enumerate() {
                if f.content.element() != s.element {
                    return Err(Error::Invalid {
                        what: "frame content kind differs from its sequence",
                        value: j as u32,
                    });
                }
                let fe = elem("frame", fa, j, 8)?;
                c.u32("pContent", fe, f.content_offset)?;
                c.u16("frames", fe + 4, f.frames)?;
                c.u16("pad16", fe + 6, f.pad16)?;
                let ce = at("content", self.contents_offset as usize, f.content_offset)?;
                c.put("content", ce, &f.content.to_bytes())?;
            }
        }
        if let Some((o, b)) = &self.extended {
            b.write(&mut c, *o as usize)?;
        }
        c.gaps(&self.gaps)?;
        Ok(c.into_bytes())
    }
}
