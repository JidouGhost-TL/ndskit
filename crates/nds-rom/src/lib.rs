//! Checked Nintendo DS cartridge headers.
//!
//! Parses the fixed 0x200-byte cartridge header, verifies its two CRC-16/MODBUS
//! checksums (header and logo), and derives the campaign's release identity
//! (`release_key`, `header_family`). Bad checksums are reported as facts rather than
//! errors so a damaged header stays inspectable.
//!
//! Field layout: `CARDRomHeader` in NitroSDK 3.0 `include/nitro/card/rom.h`, and
//! `ROM_Header` in the NitroSDK technical note "NitroROM File System Specifications"
//! (NTR-06-0037-002-A1).
#![forbid(unsafe_code)]

use std::fmt;

use formatkit_core::checksum::Crc16Params;
use formatkit_core::Reader;
use sha2::{Digest, Sha256};

/// Bytes the header occupies at the start of every cartridge image.
pub const HEADER_LEN: usize = 0x200;
/// The header fields and both checksums lie inside this prefix.
const PARSED_LEN: usize = 0x160;
/// Offset of the header CRC-16, which covers `[0, HEADER_CRC_OFFSET)`.
pub const HEADER_CRC_OFFSET: usize = 0x15E;
/// Offset of the "application final ROM offset" field.
pub const TOTAL_USED_ROM_SIZE_OFFSET: usize = 0x80;
/// Expected CRC of the boot logo region on retail cartridges.
pub const RETAIL_LOGO_CRC16: u16 = 0xCF56;

/// A header that could not be parsed.
#[derive(Debug)]
pub enum HeaderError {
    /// Fewer bytes than the parsed header prefix.
    Truncated { len: usize },
    /// A field read failed.
    Read(formatkit_core::Error),
}

impl fmt::Display for HeaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { len } => {
                write!(
                    f,
                    "cartridge header truncated: {len} bytes, need {PARSED_LEN}"
                )
            }
            Self::Read(err) => write!(f, "cartridge header read failed: {err}"),
        }
    }
}

impl std::error::Error for HeaderError {}

impl From<formatkit_core::Error> for HeaderError {
    fn from(err: formatkit_core::Error) -> Self {
        Self::Read(err)
    }
}

/// One CPU's code binary as described by the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binary {
    pub rom_offset: u32,
    pub entry: u32,
    pub ram_address: u32,
    pub size: u32,
}

/// An offset/size pair locating a table inside the cartridge image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Table {
    pub offset: u32,
    pub size: u32,
}

/// The parsed cartridge header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub title: String,
    pub game_code: String,
    pub maker_code: String,
    pub unit_code: u8,
    pub capacity_shift: u8,
    pub revision: u8,
    pub arm9: Binary,
    pub arm7: Binary,
    pub file_name_table: Table,
    pub file_allocation_table: Table,
    pub arm9_overlays: Table,
    pub arm7_overlays: Table,
    /// ROM offset of the banner file (`CARDRomHeader::banner_offset`, 0x068); 0 when absent.
    pub banner_offset: u32,
    /// "Application final ROM offset" (`CARDRomHeader::rom_size`, 0x080).
    pub total_used_rom_size: u32,
    /// ROM header size (`CARDRomHeader::header_size`, 0x084).
    pub header_size: u32,
    pub logo_crc16: u16,
    pub header_crc16: u16,
    pub logo_crc16_ok: bool,
    pub header_crc16_ok: bool,
}

fn u8_at(b: &[u8], off: usize) -> Result<u8, HeaderError> {
    Ok(Reader::new(&b[off..]).u8()?)
}

fn u16_at(b: &[u8], off: usize) -> Result<u16, HeaderError> {
    Ok(Reader::new(&b[off..]).u16_le()?)
}

fn u32_at(b: &[u8], off: usize) -> Result<u32, HeaderError> {
    Ok(Reader::new(&b[off..]).u32_le()?)
}

fn ascii(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

fn binary_at(b: &[u8], off: usize) -> Result<Binary, HeaderError> {
    Ok(Binary {
        rom_offset: u32_at(b, off)?,
        entry: u32_at(b, off + 4)?,
        ram_address: u32_at(b, off + 8)?,
        size: u32_at(b, off + 12)?,
    })
}

fn table_at(b: &[u8], off: usize) -> Result<Table, HeaderError> {
    Ok(Table {
        offset: u32_at(b, off)?,
        size: u32_at(b, off + 4)?,
    })
}

impl Header {
    /// Parse the header from the start of a cartridge image.
    pub fn parse(image: &[u8]) -> Result<Self, HeaderError> {
        if image.len() < PARSED_LEN {
            return Err(HeaderError::Truncated { len: image.len() });
        }
        let b = &image[..PARSED_LEN];
        let logo_crc16 = u16_at(b, 0x15C)?;
        let header_crc16 = u16_at(b, 0x15E)?;
        Ok(Self {
            title: ascii(&b[0x00..0x0C]),
            game_code: ascii(&b[0x0C..0x10]),
            maker_code: ascii(&b[0x10..0x12]),
            unit_code: u8_at(b, 0x12)?,
            capacity_shift: u8_at(b, 0x14)?,
            revision: u8_at(b, 0x1E)?,
            arm9: binary_at(b, 0x20)?,
            arm7: binary_at(b, 0x30)?,
            file_name_table: table_at(b, 0x40)?,
            file_allocation_table: table_at(b, 0x48)?,
            arm9_overlays: table_at(b, 0x50)?,
            arm7_overlays: table_at(b, 0x58)?,
            banner_offset: u32_at(b, 0x68)?,
            total_used_rom_size: u32_at(b, 0x80)?,
            header_size: u32_at(b, 0x84)?,
            logo_crc16,
            header_crc16,
            logo_crc16_ok: Crc16Params::MODBUS.compute(&b[0xC0..0x15C]) == logo_crc16,
            header_crc16_ok: self::header_crc16(b) == header_crc16,
        })
    }

    /// Declared cartridge capacity in bytes (128 KiB << shift), if representable.
    pub fn capacity_bytes(&self) -> Option<u64> {
        (self.capacity_shift < 32).then(|| (128 * 1024u64) << self.capacity_shift)
    }

    /// Regional variants of one title share the game code minus its region letter.
    pub fn header_family(&self) -> &str {
        self.game_code.get(..3).unwrap_or(&self.game_code)
    }
}

/// CRC-16/MODBUS of the header bytes the header checksum covers (`image[..0x15E]`).
/// Input shorter than [`HEADER_CRC_OFFSET`] is checksummed as given.
pub fn header_crc16(image: &[u8]) -> u16 {
    Crc16Params::MODBUS.compute(&image[..image.len().min(HEADER_CRC_OFFSET)])
}

/// `<GAMECODE>-r<revision>-<sha256 prefix16>`, the campaign's per-dump identity.
pub fn release_key(header: &Header, image: &[u8]) -> String {
    let digest = Sha256::digest(image);
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{}-r{}-{}", header.game_code, header.revision, hex)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic() -> Vec<u8> {
        let mut b = vec![0u8; HEADER_LEN];
        b[..6].copy_from_slice(b"NDSKIT");
        b[0x0C..0x10].copy_from_slice(b"TSTE");
        b[0x10..0x12].copy_from_slice(b"01");
        b[0x14] = 7;
        b[0x1E] = 2;
        b[0x24..0x28].copy_from_slice(&0x0200_0800u32.to_le_bytes());
        let logo = Crc16Params::MODBUS.compute(&b[0xC0..0x15C]);
        b[0x15C..0x15E].copy_from_slice(&logo.to_le_bytes());
        let crc = Crc16Params::MODBUS.compute(&b[..0x15E]);
        b[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
        b
    }

    #[test]
    fn parses_synthetic_header() {
        let b = synthetic();
        let h = Header::parse(&b).unwrap();
        assert_eq!(h.title, "NDSKIT");
        assert_eq!(h.game_code, "TSTE");
        assert_eq!(h.header_family(), "TST");
        assert_eq!(h.revision, 2);
        assert_eq!(h.arm9.entry, 0x0200_0800);
        assert_eq!(h.capacity_bytes(), Some(16 * 1024 * 1024));
        assert!(h.header_crc16_ok && h.logo_crc16_ok);
        assert!(release_key(&h, &b).starts_with("TSTE-r2-"));
    }

    #[test]
    fn corrupt_header_is_reported_not_rejected() {
        let mut b = synthetic();
        b[0x20] ^= 0xFF;
        let h = Header::parse(&b).unwrap();
        assert!(!h.header_crc16_ok);
    }

    #[test]
    fn truncated_header_errors() {
        assert!(matches!(
            Header::parse(&[0u8; 16]),
            Err(HeaderError::Truncated { len: 16 })
        ));
    }

    /// Optional sweep over real dumps: `NDSKIT_SAMPLES=<dir of .nds>` (never committed).
    #[test]
    fn sample_roms_have_valid_headers() {
        let Ok(dir) = std::env::var("NDSKIT_SAMPLES") else {
            return;
        };
        let mut seen = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("nds") {
                continue;
            }
            let image = std::fs::read(&path).unwrap();
            let h = Header::parse(&image).unwrap();
            assert!(h.header_crc16_ok, "{}: header CRC", path.display());
            assert!(h.logo_crc16_ok, "{}: logo CRC", path.display());
            seen += 1;
        }
        assert!(seen > 0, "NDSKIT_SAMPLES set but no .nds files found");
    }
}
