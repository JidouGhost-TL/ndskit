//! `AOBJ` (stored `JBOA`, `.aap`): a sprite animation object.
//!
//! ## Layout
//!
//! Read by the object's stream constructor in the decompiled program (the reader that
//! fills a 0x24-byte object: two `u8` and two `u16` header reads, the tile-bank name,
//! the palette-name list, then the animation list). Field names follow how the program
//! stores them; meanings marked *inferred* come from the corpus.
//!
//! ```text
//! "JBOA"
//! u16  tile_bytes        object +0x18 (inferred: matches the paired TBLS byte total in most files)
//! u8   attr_a            object +0x1f
//! u8   attr_b            object +0x20
//! [i16; 4] bounds        revision `Bounds` only (inferred from the corpus; no decompiled reader)
//! u16  flags             object +0x1c
//! str  tile_bank         name of the TBLS file (u32 length + bytes)
//! u32  palette count, then that many str   palette names
//! u32  animation count, then per animation:
//!     u8   a             animation +0
//!     u8   b             animation +1
//!     u32  frame count, then per frame:
//!         u32 part count,   then per part  3 x u16   (OAM attributes 0, 1, 2)
//!         u32 rect count,   then per rect  4 x i16
//!         u32 extra count,  then that many u8
//! ```
//!
//! The decompiled program reads the base revision. A second revision in the corpus
//! carries four more 16-bit values after `attr_b`; files carry no revision number, so the
//! parser accepts the revision whose grammar consumes the file exactly and rejects a file
//! both grammars would read.
#[allow(unused_imports)]
use crate::prelude::*;

use serde_json::{json, Value};

use super::{lossy, Reader, Writer};
use crate::{Error, Result};

const MAGIC: &[u8; 4] = b"JBOA";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Revision {
    /// The layout the decompiled reader implements.
    Base,
    /// Four `i16` after `attr_b` (corpus only).
    Bounds,
}

impl Revision {
    pub fn name(self) -> &'static str {
        match self {
            Revision::Base => "base",
            Revision::Bounds => "bounds",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// OAM attributes 0, 1, 2 per part.
    pub parts: Vec<[u16; 3]>,
    pub rects: Vec<[i16; 4]>,
    pub extra: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Animation {
    pub a: u8,
    pub b: u8,
    pub frames: Vec<Frame>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aobj {
    pub revision: Revision,
    pub tile_bytes: u16,
    pub attr_a: u8,
    pub attr_b: u8,
    /// Present in [`Revision::Bounds`] only.
    pub bounds: Option<[i16; 4]>,
    pub flags: u16,
    pub tile_bank: Vec<u8>,
    pub palettes: Vec<Vec<u8>>,
    pub animations: Vec<Animation>,
}

fn read(data: &[u8], revision: Revision) -> Result<Aobj> {
    let mut r = Reader::new(data, MAGIC, "AOBJ")?;
    let tile_bytes = r.u16("tile_bytes")?;
    let attr_a = r.u8("attr_a")?;
    let attr_b = r.u8("attr_b")?;
    let bounds = match revision {
        Revision::Base => None,
        Revision::Bounds => Some([
            r.i16("bounds")?,
            r.i16("bounds")?,
            r.i16("bounds")?,
            r.i16("bounds")?,
        ]),
    };
    let flags = r.u16("flags")?;
    let tile_bank = r.string("tile bank name")?;
    let n = r.count(4, "palette count")?;
    let mut palettes = Vec::with_capacity(n);
    for _ in 0..n {
        palettes.push(r.name("palette name")?);
    }
    let n = r.count(6, "animation count")?;
    let mut animations = Vec::with_capacity(n);
    for _ in 0..n {
        let a = r.u8("animation a")?;
        let b = r.u8("animation b")?;
        let nf = r.count(12, "frame count")?;
        let mut frames = Vec::with_capacity(nf);
        for _ in 0..nf {
            let np = r.count(6, "part count")?;
            let mut parts = Vec::with_capacity(np);
            for _ in 0..np {
                parts.push([r.u16("part")?, r.u16("part")?, r.u16("part")?]);
            }
            let nr = r.count(8, "rect count")?;
            let mut rects = Vec::with_capacity(nr);
            for _ in 0..nr {
                rects.push([
                    r.i16("rect")?,
                    r.i16("rect")?,
                    r.i16("rect")?,
                    r.i16("rect")?,
                ]);
            }
            let ne = r.count(1, "extra count")?;
            let extra = r.bytes(ne, "extra")?.to_vec();
            frames.push(Frame {
                parts,
                rects,
                extra,
            });
        }
        animations.push(Animation { a, b, frames });
    }
    r.finish()?;
    Ok(Aobj {
        revision,
        tile_bytes,
        attr_a,
        attr_b,
        bounds,
        flags,
        tile_bank,
        palettes,
        animations,
    })
}

impl Aobj {
    pub fn parse(data: &[u8]) -> Result<Aobj> {
        match (read(data, Revision::Base), read(data, Revision::Bounds)) {
            (Ok(_), Ok(_)) => Err(Error::Layout(
                "AOBJ: both revisions read the file; revision is ambiguous".into(),
            )),
            (Ok(o), Err(_)) | (Err(_), Ok(o)) => Ok(o),
            (Err(e), Err(_)) => Err(e),
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer::new(MAGIC);
        w.u16(self.tile_bytes);
        w.u8(self.attr_a);
        w.u8(self.attr_b);
        if let Some(b) = self.bounds {
            b.iter().for_each(|&v| w.i16(v));
        }
        w.u16(self.flags);
        w.string(&self.tile_bank);
        w.len(self.palettes.len());
        self.palettes.iter().for_each(|p| w.string(p));
        w.len(self.animations.len());
        for a in &self.animations {
            w.u8(a.a);
            w.u8(a.b);
            w.len(a.frames.len());
            for f in &a.frames {
                w.len(f.parts.len());
                f.parts.iter().flatten().for_each(|&v| w.u16(v));
                w.len(f.rects.len());
                f.rects.iter().flatten().for_each(|&v| w.i16(v));
                w.len(f.extra.len());
                w.bytes(&f.extra);
            }
        }
        w.finish()
    }

    pub fn frame_count(&self) -> usize {
        self.animations.iter().map(|a| a.frames.len()).sum()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "class": "AOBJ",
            "revision": self.revision.name(),
            "tile_bytes": self.tile_bytes,
            "attr_a": self.attr_a,
            "attr_b": self.attr_b,
            "bounds": self.bounds,
            "flags": self.flags,
            "tile_bank": lossy(&self.tile_bank),
            "palettes": self.palettes.iter().map(|p| lossy(p)).collect::<Vec<_>>(),
            "animations": self.animations.iter().map(|a| json!({
                "a": a.a,
                "b": a.b,
                "frames": a.frames.iter().map(|f| json!({
                    "parts": f.parts.iter().map(|p| oam_json(*p)).collect::<Vec<_>>(),
                    "rects": f.rects,
                    "extra": f.extra,
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }
}

/// One part's OAM attributes with the documented hardware fields split out (2D graphics
/// engine OBJ attributes: Y, shape, size, X, character name, priority, palette).
pub fn oam_json(p: [u16; 3]) -> Value {
    let [a0, a1, a2] = p;
    json!({
        "attr": p,
        "y": a0 & 0xff,
        "shape": a0 >> 14,
        "color_256": (a0 >> 13) & 1 == 1,
        "x": a1 & 0x1ff,
        "size": a1 >> 14,
        "hflip": (a1 >> 12) & 1 == 1,
        "vflip": (a1 >> 13) & 1 == 1,
        "char": a2 & 0x3ff,
        "priority": (a2 >> 10) & 3,
        "palette": a2 >> 12,
    })
}
