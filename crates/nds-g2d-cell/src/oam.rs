//! OAM attributes as stored in a cell (`NNSG2dCellOAMAttrData`: `attr0`, `attr1`,
//! `attr2`, no affine parameter word). Bit layout from NitroSDK `nitro/gx/g2_oam.h`
//! (`GX_OAM_ATTR01_*`, `GX_OAM_ATTR2_*`, `GXOamShape`, `GXOamEffect`, `GXOamMode`).
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{Error, Result};

/// `GXOamMode` (attr0 bits 10–11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjMode {
    Normal,
    /// Semi-transparent (`GX_OAM_MODE_XLU`).
    Translucent,
    /// OBJ window.
    ObjWindow,
    /// Bitmap OBJ.
    Bitmap,
}

/// `GXOamEffect`: attr0 bits 8–9 (rotate/scale enable, double size or disable) and,
/// without affine, the attr1 flip bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjEffect {
    Normal {
        flip_h: bool,
        flip_v: bool,
    },
    /// Affine; `param` is the 5-bit rotation/scale parameter number.
    Affine {
        param: u8,
        double: bool,
    },
    /// Not displayed (`GX_OAM_EFFECT_NODISPLAY`).
    Hidden,
}

/// One OBJ of a cell, as the three stored attribute words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OamAttr {
    pub attr0: u16,
    pub attr1: u16,
    pub attr2: u16,
}

/// OBJ sizes in pixels by `[shape][size]` (`GXOamShape`).
const SIZES: [[(u32, u32); 4]; 3] = [
    [(8, 8), (16, 16), (32, 32), (64, 64)],
    [(16, 8), (32, 8), (32, 16), (64, 32)],
    [(8, 16), (8, 32), (16, 32), (32, 64)],
];

impl OamAttr {
    /// Reject the one combination the hardware does not define (shape 3).
    pub fn validate(&self) -> Result<()> {
        if self.shape_code() == 3 {
            return Err(Error::Invalid {
                what: "OAM shape",
                value: self.attr0 as u32,
            });
        }
        Ok(())
    }

    /// Y within the cell (`attr0` bits 0–7), wrapped to −128..=127 as
    /// `NNS_G2dRepeatYinCellSpace` does.
    pub fn y(&self) -> i16 {
        let y = (self.attr0 & 0xFF) as i16;
        if y > 127 {
            y | !0xFF
        } else {
            y
        }
    }

    /// X within the cell (`attr1` bits 0–8), wrapped above 255 to negative as
    /// `NNS_G2dRepeatXinCellSpace` does.
    pub fn x(&self) -> i16 {
        let x = (self.attr1 & 0x1FF) as i16;
        if x > 255 {
            x | !0xFF
        } else {
            x
        }
    }

    pub fn effect(&self) -> ObjEffect {
        match (self.attr0 >> 8) & 3 {
            0 => ObjEffect::Normal {
                flip_h: self.attr1 & 0x1000 != 0,
                flip_v: self.attr1 & 0x2000 != 0,
            },
            2 => ObjEffect::Hidden,
            r => ObjEffect::Affine {
                param: ((self.attr1 >> 9) & 0x1F) as u8,
                double: r == 3,
            },
        }
    }

    pub fn mode(&self) -> ObjMode {
        match (self.attr0 >> 10) & 3 {
            0 => ObjMode::Normal,
            1 => ObjMode::Translucent,
            2 => ObjMode::ObjWindow,
            _ => ObjMode::Bitmap,
        }
    }

    pub fn mosaic(&self) -> bool {
        self.attr0 & 0x1000 != 0
    }

    /// 256-colour (8 bpp) OBJ.
    pub fn is_8bpp(&self) -> bool {
        self.attr0 & 0x2000 != 0
    }

    pub fn shape_code(&self) -> u8 {
        (self.attr0 >> 14) as u8
    }

    pub fn size_code(&self) -> u8 {
        (self.attr1 >> 14) as u8
    }

    /// Width and height in pixels, if the shape is defined.
    pub fn dimensions(&self) -> Option<(u32, u32)> {
        SIZES
            .get(self.shape_code() as usize)
            .map(|r| r[self.size_code() as usize])
    }

    /// Character name (`attr2` bits 0–9).
    pub fn char_name(&self) -> u16 {
        self.attr2 & 0x3FF
    }

    pub fn priority(&self) -> u8 {
        ((self.attr2 >> 10) & 3) as u8
    }

    /// Palette number (`cParam`, `attr2` bits 12–15).
    pub fn palette(&self) -> u8 {
        (self.attr2 >> 12) as u8
    }

    pub(crate) fn to_bytes(self) -> [u8; 6] {
        let mut b = [0; 6];
        b[0..2].copy_from_slice(&self.attr0.to_le_bytes());
        b[2..4].copy_from_slice(&self.attr1.to_le_bytes());
        b[4..6].copy_from_slice(&self.attr2.to_le_bytes());
        b
    }
}
