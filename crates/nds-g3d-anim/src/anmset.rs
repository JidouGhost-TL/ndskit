//! The animation set block shared by every animation file, and the animation header.
//!
//! Source: `G3D_BinaryFormat.pdf` §3.1.4 (AnmHeader, table 3-4) and §3.3–3.7 (each
//! `*AnmSet` is a block header, a dictionary with 4-byte entries, and the animations);
//! `res_struct.h` `NNSG3dResAnmSet`, `NNSG3dResDictAnmSetData` (`u32 offset` from the
//! block header), `NNSG3dResAnmHeader`.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::{Error, Result};

use crate::dict::ResDict;
use crate::file::G3dFrame;
use crate::layout::{Bytes, Canvas, Claims, Residue};

/// `NNSG3dResAnmHeader`: `u8 category0; u8 revision; u16 category1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnmHeader {
    /// `'J'`, `'M'` or `'V'`.
    pub category0: u8,
    pub revision: u8,
    /// The multi-character constant (`'CA'` is `0x4341`, stored as the bytes `A C`).
    pub category1: u16,
}

impl AnmHeader {
    pub(crate) fn parse(b: &Bytes, at: usize, c0: u8, c1: &[u8; 2]) -> Result<Self> {
        let h = Self {
            category0: b.u8(at)?,
            revision: b.u8(at + 1)?,
            category1: b.u16(at + 2)?,
        };
        let want = (c1[0] as u16) << 8 | c1[1] as u16;
        if h.category0 != c0 || h.category1 != want {
            return Err(Error::Malformed(format!(
                "animation header {:?}/{:#06x} is not {:?}/{:?}",
                h.category0 as char,
                h.category1,
                c0 as char,
                String::from_utf8_lossy(c1)
            )));
        }
        Ok(h)
    }

    pub(crate) fn write(&self, c: &mut Canvas, at: usize) -> Result<()> {
        c.u8(at, self.category0)?;
        c.u8(at + 1, self.revision)?;
        c.u16(at + 2, self.category1)
    }

    /// `category1` in reading order (`"CA"`).
    pub fn category1_str(&self) -> String {
        let [lo, hi] = self.category1.to_le_bytes();
        String::from_utf8_lossy(&[hi, lo]).into_owned()
    }
}

mod sealed {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use crate::layout::{Bytes, Canvas, Claims};
    use formatkit_core::Result;

    /// The located parse/write pair behind [`super::Anim`] (crate-internal).
    pub trait Codec: Sized {
        fn parse(b: &Bytes, at: usize, claims: &mut Claims) -> Result<Self>;
        fn write(&self, c: &mut Canvas, at: usize) -> Result<()>;
    }
}
pub(crate) use sealed::Codec;

/// One animation kind stored in an animation set (sealed: implemented by the five
/// animation types of this crate).
pub trait Anim: sealed::Codec {
    /// File signature (`BCA0`).
    const FILE_SIG: [u8; 4];
    /// Block kind (`JNT0`).
    const BLOCK_KIND: [u8; 4];
    /// `category0` (`'J'`).
    const CATEGORY0: u8;
    /// `category1` in reading order (`"CA"`).
    const CATEGORY1: [u8; 2];
}

/// A whole animation file: framing, the set's dictionary (entry data is each
/// animation's offset from the block header) and the animations in dictionary order.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimFile<A> {
    pub frame: G3dFrame,
    /// Declared block size (block header included).
    pub block_size: u32,
    /// Dictionary entry `i` names `anims[i]` and stores its offset.
    pub dict: ResDict<u32>,
    pub anims: Vec<A>,
    /// Uncovered non-zero bytes of the block (see [`crate::layout`]).
    pub residue: Residue,
}

impl<A: Anim> AnimFile<A> {
    /// Parse a complete file.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let framed = G3dFrame::parse(data, &A::FILE_SIG, &A::BLOCK_KIND)?;
        let block = framed.block;
        let b = Bytes::new(block);
        let mut claims = Claims::default();
        claims.claim(0, 8);
        let dict = ResDict::<u32>::parse(&b, 8, &mut claims)?;
        let mut anims = Vec::with_capacity(dict.entries.len());
        for (i, (name, off)) in dict.entries.iter().enumerate() {
            let at = *off as usize;
            if at < 8 || at >= block.len() {
                return Err(Error::Malformed(format!(
                    "animation {i} ({name:?}) offset {at:#x} outside block"
                )));
            }
            let anim = A::parse(&b, at, &mut claims).map_err(|e| {
                Error::Malformed(format!("animation {i} ({name:?}) at {at:#x}: {e}"))
            })?;
            anims.push(anim);
        }
        let residue = claims.residue(block);
        Ok(Self {
            frame: framed.frame,
            block_size: block.len() as u32,
            dict,
            anims,
            residue,
        })
    }

    /// Write the file back.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        if self.anims.len() != self.dict.entries.len() {
            return Err(Error::Malformed(format!(
                "{} animations for {} dictionary entries",
                self.anims.len(),
                self.dict.entries.len()
            )));
        }
        let mut c = Canvas::new(self.block_size as usize);
        c.residue(&self.residue)?;
        c.put(0, &A::BLOCK_KIND)?;
        c.u32(4, self.block_size)?;
        self.dict.write(&mut c, 8)?;
        for ((_, off), anim) in self.dict.entries.iter().zip(&self.anims) {
            anim.write(&mut c, *off as usize)?;
        }
        self.frame.write(c.as_bytes())
    }

    /// Animation names in index order.
    pub fn names(&self) -> Vec<String> {
        self.dict
            .entries
            .iter()
            .map(|(n, _)| n.as_str_lossy())
            .collect()
    }
}
