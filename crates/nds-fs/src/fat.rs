//! File allocation table (FAT).
//!
//! Source: NitroSDK technical note "NitroROM File System Specifications"
//! (NTR-06-0037-002-A1, released 2006-02-02), section 1(e) `ROM_FAT`; and NitroSDK 3.0
//! `include/nitro/fs/archive.h` `FSArchiveFAT { u32 top; u32 bottom; }`.
//!
//! The table is an array of 8-byte records indexed by file id (0x0000..=0xEFFF). Each
//! record holds the ROM offset of the file's first byte (`top`/`head`) and the ROM
//! offset one past its last byte (`bottom`/`tail`). Unused file ids carry `{0, 0}`.

use crate::FsError;
use formatkit_core::u32_at;

/// Bytes per FAT record.
pub const FAT_ENTRY_LEN: usize = 8;
/// File ids range over `0..MAX_FILES`; ids from 0xF000 up name directories.
pub const MAX_FILES: usize = 0xF000;

/// One FAT record: the half-open ROM range `[start, end)` of one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FatEntry {
    /// `top` / `head`: ROM offset of the first byte.
    pub start: u32,
    /// `bottom` / `tail`: ROM offset one past the last byte.
    pub end: u32,
}

impl FatEntry {
    /// Length in bytes (`end - start`); 0 for a malformed reversed entry.
    pub fn len(&self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    /// True for zero-length entries (including the `{0, 0}` unused-id marker).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The `{0, 0}` record the format uses for an unused file id.
    pub fn is_unused(&self) -> bool {
        self.start == 0 && self.end == 0
    }
}

/// The parsed FAT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fat {
    pub entries: Vec<FatEntry>,
}

impl Fat {
    /// Parse a FAT from its table bytes, checking every entry lies inside an image of
    /// `image_len` bytes.
    pub fn parse(table: &[u8], image_len: usize) -> Result<Self, FsError> {
        if !table.len().is_multiple_of(FAT_ENTRY_LEN) {
            return Err(FsError::malformed(
                "FAT",
                format!("size {} is not a multiple of 8", table.len()),
            ));
        }
        let count = table.len() / FAT_ENTRY_LEN;
        if count > MAX_FILES {
            return Err(FsError::malformed(
                "FAT",
                format!("{count} entries exceed the 0xF000 file-id space"),
            ));
        }
        // `count` is bounded by the table, which is bounded by the image.
        let mut entries = Vec::with_capacity(count);
        for id in 0..count {
            let off = id * FAT_ENTRY_LEN;
            let entry = FatEntry {
                start: u32_at(table, off)?,
                end: u32_at(table, off + 4)?,
            };
            if entry.end < entry.start || entry.end as usize > image_len {
                return Err(FsError::FileOutOfBounds {
                    id: id as u16,
                    start: entry.start,
                    end: entry.end,
                    image_len,
                });
            }
            entries.push(entry);
        }
        Ok(Self { entries })
    }

    /// Serialize back to table bytes (lossless).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.entries.len() * FAT_ENTRY_LEN);
        for e in &self.entries {
            out.extend_from_slice(&e.start.to_le_bytes());
            out.extend_from_slice(&e.end.to_le_bytes());
        }
        out
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, id: u16) -> Option<FatEntry> {
        self.entries.get(id as usize).copied()
    }
}
