//! Minimal SDAT file-table walker.
//!
//! TEMPORARY — remove when the `nds-snd` SDAT reader (batch 7, branch `formats/snd`)
//! merges; callers should switch to it. It only lists the files in the `FAT` block, which
//! is all this crate needs to pull SWAR and STRM files out of sound archives.
//!
//! Source: NITRO-System `include/nnsys/snd/sndarc.h` — `NNSSndArcHeader` (file header,
//! then `symbolDataOffset/Size`, `infoOffset/Size`, `fatOffset/Size`,
//! `fileImageOffset/Size`), `NNSSndArcFat` (block header, `u32 count`,
//! `NNSSndArcFileInfo files[count]`) and `NNSSndArcFileInfo` (`u32 offset; u32 size;
//! void *mem; u32 reserved;`, offsets from the archive start).

use crate::{need, u32_at, WaveError};

/// Upper bound on FAT entries before allocating.
pub const MAX_FILES: u32 = 1 << 20;

/// `(file id, bytes)` for every in-bounds FAT entry of an SDAT image.
pub fn files(sdat: &[u8]) -> Result<Vec<(u32, &[u8])>, WaveError> {
    need("SDAT header", sdat, 0x40)?;
    if &sdat[0..4] != b"SDAT" {
        return Err(WaveError::Blocks("not an SDAT".into()));
    }
    let fat = u32_at(sdat, 0x20) as usize;
    need("SDAT FAT", sdat, fat.saturating_add(12))?;
    if &sdat[fat..fat + 4] != b"FAT " {
        return Err(WaveError::Blocks("FAT block signature".into()));
    }
    let count = u32_at(sdat, fat + 8);
    if count > MAX_FILES {
        return Err(WaveError::InvalidField {
            what: "SDAT FAT count",
            value: count.into(),
        });
    }
    need("SDAT FAT entries", sdat, fat + 12 + 16 * count as usize)?;
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let e = fat + 12 + 16 * i as usize;
        let off = u32_at(sdat, e) as usize;
        let size = u32_at(sdat, e + 4) as usize;
        if let Some(b) = off.checked_add(size).and_then(|end| sdat.get(off..end)) {
            out.push((i, b));
        }
    }
    Ok(out)
}
