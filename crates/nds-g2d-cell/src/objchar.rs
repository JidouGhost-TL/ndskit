//! OBJ character addressing over `nds-g2d` character data.
//!
//! These helpers resolve where an OBJ's characters live in a character file, so code
//! other than [`crate::render`] (exporters, the CLI, tools pairing cells with NCGR/NCBR
//! files) does not have to repeat the rules. They are generic OBJ/character rules, not
//! cell-bank rules, and belong in `nds-g2d` next to [`nds_g2d::CharacterData`]; they live
//! here only because that crate is being extended in parallel. Move them there (and
//! re-export from here) once it is free.
//!
//! Rules, from the NITRO Programming Manual (OBJ character name and mapping modes):
//! * **1D mapping**: an OBJ's characters are consecutive, starting `charName × boundary`
//!   bytes into the character area (boundary 32, 64, 128 or 256 bytes), in row-major
//!   order of the OBJ's 8×8 tiles; one character is 32 bytes at 4 bpp, 64 at 8 bpp.
//! * **2D mapping**: the character area is a sheet 32 names wide, a name is 32 bytes, and
//!   an 8 bpp character covers two names, so tile `(tx, ty)` of an OBJ is name
//!   `charName + ty × 32 + tx × (1 or 2)`.
//! * A VRAM-transfer cell bank adds the cell's `srcDataOffset` to every address (`base`).
//!
//! Bitmap-layout (NCBR) data with no 2D size is read as one `w × h` bitmap per OBJ, rows
//! of pixels starting at the OBJ's character address (the form g2dcvtr `-bmp` describes).
//! That reading is an inference checked against the corpus, not a documented rule.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::cell::MappingMode;
use nds_g2d::{Bpp, CharacterData, CharacterLayout};

/// Bytes per 2D-mapping character name.
pub const NAME_BYTES: usize = 32;
/// Width of the 2D-mapping character sheet, in names.
pub const SHEET_NAMES: usize = 32;

/// The mapping an OBJ uses: the bank's, or, for the early converter's non-enum value
/// ([`MappingMode::Undefined`]), the one the character file declares.
pub fn effective_mapping(bank_mapping: MappingMode, chars: &CharacterData) -> MappingMode {
    match bank_mapping {
        MappingMode::Undefined(_) => match chars.mapping.boundary_bytes() {
            Some(32) => MappingMode::OneD32,
            Some(64) => MappingMode::OneD64,
            Some(128) => MappingMode::OneD128,
            Some(256) => MappingMode::OneD256,
            _ => MappingMode::TwoD,
        },
        m => m,
    }
}

/// Byte address of the OBJ's first character: `base + charName × boundary` in 1D mapping,
/// `base + charName × 32` in 2D mapping.
pub fn obj_start(mapping: MappingMode, char_name: u16, base: usize) -> usize {
    base + usize::from(char_name) * mapping.boundary().unwrap_or(NAME_BYTES)
}

/// Byte address of tile `(tx, ty)` of an OBJ `width_tiles` tiles wide.
pub fn tile_address(
    mapping: MappingMode,
    char_name: u16,
    base: usize,
    eight_bpp: bool,
    width_tiles: usize,
    tx: usize,
    ty: usize,
) -> usize {
    match mapping.boundary() {
        Some(b) => {
            let char_bytes = if eight_bpp { 64 } else { 32 };
            base + usize::from(char_name) * b + (ty * width_tiles + tx) * char_bytes
        }
        None => {
            let step = if eight_bpp { 2 } else { 1 };
            base + (usize::from(char_name) + ty * SHEET_NAMES + tx * step) * NAME_BYTES
        }
    }
}

/// The 8×8 palette indices of the character at byte address `address`, through
/// [`CharacterData::char_indices`] (which applies the file's own layout). `None` when the
/// address is past the data.
pub fn tile_indices(chars: &CharacterData, address: usize) -> Option<[u8; 64]> {
    let width = chars.size_in_chars().map(|(w, _)| w);
    chars.char_indices(address / chars.bpp().char_bytes(), width)
}

/// True when OBJs read `chars` as 1D bitmaps ([`read_bitmap_1d`]) rather than as 8×8
/// characters: bitmap-layout data without a 2D size.
pub fn is_bitmap_1d(chars: &CharacterData) -> bool {
    chars.layout() == CharacterLayout::Bitmap && chars.size_in_chars().is_none()
}

/// Palette indices of a `w × h` pixel bitmap starting at byte `start` (row-major; 4 bpp
/// pixels low nibble first). Pixels past the end of the data are `None`.
pub fn read_bitmap_1d(chars: &CharacterData, start: usize, w: usize, h: usize) -> Vec<Option<u8>> {
    let eight = chars.bpp() == Bpp::Eight;
    (0..w * h)
        .map(|n| {
            let at = if eight { start + n } else { start + n / 2 };
            let b = *chars.data.get(at)?;
            Some(if eight {
                b
            } else if n.is_multiple_of(2) {
                b & 0xF
            } else {
                b >> 4
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn one_d_addresses_are_consecutive_from_the_boundary() {
        let m = MappingMode::OneD128;
        assert_eq!(obj_start(m, 3, 0x40), 0x40 + 3 * 128);
        // A 4×2-tile OBJ: tile (1, 1) is the 6th character after the start.
        assert_eq!(
            tile_address(m, 3, 0x40, false, 4, 1, 1),
            0x40 + 384 + 5 * 32
        );
        assert_eq!(tile_address(m, 3, 0, true, 4, 1, 1), 384 + 5 * 64);
    }

    #[test]
    fn two_d_addresses_walk_a_32_name_sheet() {
        let m = MappingMode::TwoD;
        assert_eq!(obj_start(m, 5, 0), 5 * 32);
        assert_eq!(tile_address(m, 5, 0, false, 4, 1, 2), (5 + 64 + 1) * 32);
        // 8 bpp characters span two names.
        assert_eq!(tile_address(m, 5, 0, true, 4, 1, 2), (5 + 64 + 2) * 32);
    }
}
