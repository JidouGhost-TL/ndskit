//! ARM9 / ARM7 overlay header tables (OVT).
//!
//! Sources:
//! * NitroSDK 3.0 `include/nitro/fs/overlay.h` (rev 1.12) `FSOverlayInfoHeader`, the
//!   "NitroROM-formatted OVT element": eight 32-bit words `id`, `ram_address`,
//!   `ram_size`, `bss_size`, `sinit_init`, `sinit_init_end`, `file_id`, then the
//!   bitfields `compressed:24` and `flag:8`.
//! * NitroSDK technical note "NitroROM File System Specifications"
//!   (NTR-06-0037-002-A1), section 1(d) `ROM_OVT`, for the flag values
//!   (compressed = 0x01, authentication code included = 0x02) and the meaning of
//!   `compressed` ("overlay size after compressed").
//!
//! Derivation notes (our corpus, see the plan):
//! * Record size is 32 bytes, as `FSOverlayInfoHeader` defines. The technical note
//!   additionally lists a `reserved` word, but every corpus table size is a multiple
//!   of 32 and decodes correctly only at 32 (header table size 224 = 7 records).
//! * Bitfield placement follows the header with the ARM toolchain's little-endian
//!   LSB-first bitfield allocation: `compressed` = bits 0-23 of word 7, `flag` = bits
//!   24-31 (byte +0x1F). The technical note's prose places `flag` at byte +0 of the
//!   word instead; no corpus overlay is compressed, so this is not yet confirmed
//!   either way. Re-serialization is lossless regardless of which reading is right.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::FsError;
use formatkit_core::u32_at;

/// Bytes per overlay-table record.
pub const OVERLAY_ENTRY_LEN: usize = 32;
/// `flag` bit: the overlay image is stored compressed (by the SDK's `compstatic`).
pub const OVERLAY_FLAG_COMPRESSED: u8 = 0x01;
/// `flag` bit: the overlay carries an authentication code.
pub const OVERLAY_FLAG_AUTHENTICATED: u8 = 0x02;

/// Which CPU an overlay table belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Processor {
    /// Main processor; header table at 0x050 (`main_ovt`).
    Arm9,
    /// Sub processor; header table at 0x058 (`sub_ovt`).
    Arm7,
}

impl Processor {
    pub fn label(self) -> &'static str {
        match self {
            Self::Arm9 => "arm9",
            Self::Arm7 => "arm7",
        }
    }
}

/// One overlay-table record, every field the official structure defines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayEntry {
    /// Own overlay id (equal to the record's index in the table).
    pub id: u32,
    /// Load address.
    pub ram_address: u32,
    /// Size of the text+data image once loaded (uncompressed).
    pub ram_size: u32,
    /// Size of the bss section.
    pub bss_size: u32,
    /// Static-initializer table start address.
    pub sinit_init: u32,
    /// Static-initializer table end address.
    pub sinit_init_end: u32,
    /// FAT file id holding the overlay image.
    pub file_id: u32,
    /// 24-bit "overlay size after compressed".
    pub compressed_size: u32,
    /// Multi-purpose flag byte ([`OVERLAY_FLAG_COMPRESSED`], [`OVERLAY_FLAG_AUTHENTICATED`]).
    pub flag: u8,
}

impl OverlayEntry {
    /// Decode one 32-byte record.
    pub fn parse(record: &[u8]) -> Result<Self, FsError> {
        let w = |i: usize| u32_at(record, i * 4);
        let packed = w(7)?;
        Ok(Self {
            id: w(0)?,
            ram_address: w(1)?,
            ram_size: w(2)?,
            bss_size: w(3)?,
            sinit_init: w(4)?,
            sinit_init_end: w(5)?,
            file_id: w(6)?,
            compressed_size: packed & 0x00FF_FFFF,
            flag: (packed >> 24) as u8,
        })
    }

    /// Encode back to a 32-byte record. Fails if `compressed_size` exceeds 24 bits.
    pub fn to_bytes(&self) -> Result<[u8; OVERLAY_ENTRY_LEN], FsError> {
        if self.compressed_size > 0x00FF_FFFF {
            return Err(FsError::malformed(
                "overlay table",
                format!(
                    "overlay {} compressed size {:#x} exceeds 24 bits",
                    self.id, self.compressed_size
                ),
            ));
        }
        let words = [
            self.id,
            self.ram_address,
            self.ram_size,
            self.bss_size,
            self.sinit_init,
            self.sinit_init_end,
            self.file_id,
            self.compressed_size | (u32::from(self.flag) << 24),
        ];
        let mut out = [0u8; OVERLAY_ENTRY_LEN];
        for (chunk, word) in out.chunks_exact_mut(4).zip(words) {
            chunk.copy_from_slice(&word.to_le_bytes());
        }
        Ok(out)
    }

    /// The stored image is compressed and must be decompressed before use.
    pub fn is_compressed(&self) -> bool {
        self.flag & OVERLAY_FLAG_COMPRESSED != 0
    }

    /// The overlay carries an authentication code.
    pub fn is_authenticated(&self) -> bool {
        self.flag & OVERLAY_FLAG_AUTHENTICATED != 0
    }
}

/// Parse a whole overlay table (its header-declared extent).
pub fn parse_table(table: &[u8]) -> Result<Vec<OverlayEntry>, FsError> {
    if !table.len().is_multiple_of(OVERLAY_ENTRY_LEN) {
        return Err(FsError::malformed(
            "overlay table",
            format!("size {} is not a multiple of 32", table.len()),
        ));
    }
    table
        .chunks_exact(OVERLAY_ENTRY_LEN)
        .map(OverlayEntry::parse)
        .collect()
}

/// Serialize an overlay table (lossless inverse of [`parse_table`]).
pub fn table_to_bytes(entries: &[OverlayEntry]) -> Result<Vec<u8>, FsError> {
    let mut out = Vec::with_capacity(entries.len() * OVERLAY_ENTRY_LEN);
    for e in entries {
        out.extend_from_slice(&e.to_bytes()?);
    }
    Ok(out)
}
