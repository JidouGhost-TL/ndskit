//! Manifest encodings shared by unpack and pack: name tables, overlay records, header
//! field slots, and small JSON accessors.

use ndskit::fs::{Fnt, FntDir, FntEntry, FntEntryKind, OverlayEntry};
use serde_json::{json, Value};

use super::store::{hex, unhex};

/// Manifest schema.
pub const SCHEMA: &str = "ndskit.rom-rebuild/1";
/// Deepest container nesting unpacked (as `assets`).
pub const MAX_DEPTH: usize = 6;

/// Header words that pack derives from the layout (`CARDRomHeader`, NitroSDK
/// `include/nitro/card/rom.h`): offset in the header and what fills it.
pub const ARM9_ROM_OFFSET: usize = 0x20;
pub const ARM9_SIZE: usize = 0x2C;
pub const ARM7_ROM_OFFSET: usize = 0x30;
pub const ARM7_SIZE: usize = 0x3C;
pub const FNT_REGION: usize = 0x40;
pub const FAT_REGION: usize = 0x48;
pub const OVT9_REGION: usize = 0x50;
pub const OVT7_REGION: usize = 0x58;
pub const BANNER_OFFSET: usize = 0x68;
pub const SECURE_CRC: usize = 0x6C;
pub const ROM_SIZE: usize = 0x80;
pub const LOGO_CRC: usize = 0x15C;
pub const HEADER_CRC: usize = 0x15E;
/// `CARDRomHeaderTWL` (TwlSDK `card_types.h`): `main_ltd_rom_offset`, `main_ltd_size`,
/// `sub_ltd_rom_offset`, `sub_ltd_size`, `digest_tabel1`, `digest_tabel2`.
pub const TWL_ARM9I_OFFSET: usize = 0x1C0;
pub const TWL_ARM9I_SIZE: usize = 0x1CC;
pub const TWL_ARM7I_OFFSET: usize = 0x1D0;
pub const TWL_ARM7I_SIZE: usize = 0x1DC;
pub const TWL_DIGEST1: usize = 0x1F0;
pub const TWL_DIGEST2: usize = 0x1F8;
/// The TWL header (with its signature) occupies the first 4 KiB.
pub const TWL_HEADER_LEN: usize = 0x1000;
/// The secure area the header's `secure_crc` covers.
pub const SECURE_AREA: std::ops::Range<usize> = 0x4000..0x8000;
/// `CARD_ROM_DOWNLOAD_SIGNATURE_SIZE` (TwlSDK `card_types.h`): DS Download Play
/// signature data sometimes attached at the end of the NTR region (`rom_size`).
pub const DOWNLOAD_SIGNATURE_LEN: usize = 136;

pub fn u32_at(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4)
        .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
        .unwrap_or(0)
}

pub fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

pub fn put_u16(b: &mut [u8], at: usize, v: u16) {
    b[at..at + 2].copy_from_slice(&v.to_le_bytes());
}

pub fn get_u64(v: &Value, k: &str) -> Result<u64, String> {
    v.get(k)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("manifest: missing number {k:?}"))
}

pub fn get_usize(v: &Value, k: &str) -> Result<usize, String> {
    get_u64(v, k).map(|n| n as usize)
}

pub fn get_str<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    v.get(k)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("manifest: missing string {k:?}"))
}

fn name_json(name: &[u8]) -> Value {
    if name.iter().all(|&c| (0x20..0x7F).contains(&c)) {
        Value::String(String::from_utf8_lossy(name).into_owned())
    } else {
        json!({ "hex": hex(name) })
    }
}

fn name_from(v: &Value) -> Result<Vec<u8>, String> {
    match v {
        Value::String(s) => Ok(s.as_bytes().to_vec()),
        _ => unhex(
            v.get("hex")
                .and_then(Value::as_str)
                .ok_or("manifest: bad name")?,
        ),
    }
}

/// A name table as JSON: every directory record with its stored fields and entries.
pub fn fnt_json(f: &Fnt) -> Value {
    json!(f
        .dirs
        .iter()
        .map(|d| json!({
            "entry_start": d.entry_start,
            "first_file_id": d.first_file_id,
            "parent": d.parent,
            "entries": d.entries.iter().map(|e| match e.kind {
                FntEntryKind::File => json!([name_json(&e.name)]),
                FntEntryKind::Directory(id) => json!([name_json(&e.name), id]),
            }).collect::<Vec<_>>(),
        }))
        .collect::<Vec<_>>())
}

pub fn fnt_from_json(v: &Value) -> Result<Fnt, String> {
    let dirs = v.as_array().ok_or("manifest: name table is not an array")?;
    let mut out = Vec::with_capacity(dirs.len());
    for d in dirs {
        let mut entries = Vec::new();
        for e in d
            .get("entries")
            .and_then(Value::as_array)
            .ok_or("manifest: directory without entries")?
        {
            let name = name_from(&e[0])?;
            let kind = match e.get(1).and_then(Value::as_u64) {
                Some(id) => FntEntryKind::Directory(id as u16),
                None => FntEntryKind::File,
            };
            entries.push(FntEntry { name, kind });
        }
        out.push(FntDir {
            entry_start: get_u64(d, "entry_start")? as u32,
            first_file_id: get_u64(d, "first_file_id")? as u16,
            parent: get_u64(d, "parent")? as u16,
            entries,
        });
    }
    Ok(Fnt { dirs: out })
}

/// An overlay record as `[id, ram_address, ram_size, bss_size, sinit_init,
/// sinit_init_end, file_id, compressed_size, flag]`.
pub fn ovt_json(e: &OverlayEntry) -> Value {
    json!([
        e.id,
        e.ram_address,
        e.ram_size,
        e.bss_size,
        e.sinit_init,
        e.sinit_init_end,
        e.file_id,
        e.compressed_size,
        e.flag
    ])
}

pub fn ovt_from_json(v: &Value) -> Result<OverlayEntry, String> {
    let w = |i: usize| {
        v.get(i)
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("manifest: overlay record field {i}"))
    };
    Ok(OverlayEntry {
        id: w(0)? as u32,
        ram_address: w(1)? as u32,
        ram_size: w(2)? as u32,
        bss_size: w(3)? as u32,
        sinit_init: w(4)? as u32,
        sinit_init_end: w(5)? as u32,
        file_id: w(6)? as u32,
        compressed_size: w(7)? as u32,
        flag: w(8)? as u8,
    })
}
