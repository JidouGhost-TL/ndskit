//! Golden-corpus test over real cartridge images (see `CONVENTIONS.md`, "Corpus tests").
//!
//! Key `rom-header`: one image per sample. The digest records the parsed header layout
//! (binaries, tables, sizes, unit and capacity), both header checksums (stored and
//! whether they verify), and how the image size relates to the declared used size.
//! Identifying header text is reduced to a hash. Skips unless `FORMATKIT_CORPUS_DIR` is
//! set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use nds_rom::{Binary, Header, Table};
use serde_json::json;

fn binary(b: &Binary) -> serde_json::Value {
    json!({"rom_offset": b.rom_offset, "entry": b.entry, "ram_address": b.ram_address, "size": b.size})
}

fn table(t: &Table) -> serde_json::Value {
    json!({"offset": t.offset, "size": t.size})
}

struct HeaderSubject;

impl Digest for HeaderSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let h = Header::parse(bytes)
            .map_err(|e| formatkit_core::Error::Malformed(format!("header: {e}")))?;
        let mut coverage = BTreeSet::new();
        coverage.insert(format!("unit:{}", h.unit_code));
        coverage.insert(format!("revision:{}", h.revision.min(2)));
        coverage.insert(format!(
            "header-crc:{}",
            if h.header_crc16_ok { "ok" } else { "mismatch" }
        ));
        coverage.insert(format!(
            "logo-crc:{}",
            if h.logo_crc16_ok { "ok" } else { "mismatch" }
        ));
        coverage.insert(format!("header-size:{:#x}", h.header_size));
        for (name, t) in [
            ("arm9-overlays", h.arm9_overlays),
            ("arm7-overlays", h.arm7_overlays),
        ] {
            coverage.insert(format!(
                "{name}:{}",
                if t.size == 0 { "none" } else { "present" }
            ));
        }
        coverage.insert(format!(
            "banner:{}",
            if h.banner_offset == 0 {
                "none"
            } else {
                "present"
            }
        ));
        let len = bytes.len() as u64;
        let used = u64::from(h.total_used_rom_size);
        coverage.insert(
            match len.cmp(&used) {
                std::cmp::Ordering::Less => "image:shorter-than-used",
                std::cmp::Ordering::Equal => "image:trimmed",
                std::cmp::Ordering::Greater if Some(len) == h.capacity_bytes() => {
                    "image:full-capacity"
                }
                std::cmp::Ordering::Greater => "image:padded",
            }
            .into(),
        );
        with_file_hash(
            json!({
                "coverage": coverage,
                "identity_hash": hash_bytes(format!("{}\0{}\0{}", h.title, h.game_code, h.maker_code).as_bytes()),
                "unit_code": h.unit_code,
                "capacity_shift": h.capacity_shift,
                "revision": h.revision,
                "arm9": binary(&h.arm9),
                "arm7": binary(&h.arm7),
                "file_name_table": table(&h.file_name_table),
                "file_allocation_table": table(&h.file_allocation_table),
                "arm9_overlays": table(&h.arm9_overlays),
                "arm7_overlays": table(&h.arm7_overlays),
                "banner_offset": h.banner_offset,
                "total_used_rom_size": h.total_used_rom_size,
                "header_size": h.header_size,
                "logo_crc16": h.logo_crc16,
                "header_crc16": h.header_crc16,
                "logo_crc16_ok": h.logo_crc16_ok,
                "header_crc16_ok": h.header_crc16_ok,
                "image_len": bytes.len(),
            }),
            bytes,
        )
    }
}

#[test]
fn rom_header_matches_spec() {
    formatkit_corpus_test::run_dir("rom-header", &HeaderSubject);
}
