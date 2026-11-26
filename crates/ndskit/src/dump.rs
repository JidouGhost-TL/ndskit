//! `ndskit rom static` (`dump-static`): the static research layer for one cartridge image.
//!
//! Writes `header.json`, `files.jsonl`, `overlays.json` and `manifest.json` into an output
//! directory. Overlay records follow `FSOverlayInfo` (NitroSDK 3.0 `include/nitro/fs/overlay.h`);
//! each overlay's static-initializer functions are read from its own image bytes, because
//! `[sinit_init, sinit_init_end)` is an array of u32 code pointers inside `[ram_address,
//! ram_address + ram_size)`. Those are the addresses the dynamic layer hooks. Compressed
//! overlays are expanded first (`nds_compress::backward`), as `FS_StartOverlay` does.

use std::path::Path;

use ndskit::compress::{backward, DEFAULT_MAX_OUTPUT};
use ndskit::fs::{FileKind, FileSystem, OverlayEntry, Processor};
use ndskit::rom::{release_key, Header};
use serde_json::{json, Value};

const SCHEMA: &str = "ndskit.static-layer/1";

fn hex(v: u32) -> String {
    format!("0x{v:08x}")
}

/// The initializer function pointers of one overlay, read from its RAM image (the stored
/// file, expanded first when the record is flagged compressed).
fn sinit_functions(ov: &OverlayEntry, image: Option<&[u8]>, decode_error: Option<&str>) -> Value {
    if ov.sinit_init_end <= ov.sinit_init {
        return json!({"status": "none", "functions": []});
    }
    if let Some(e) = decode_error {
        return json!({"status": "unread_decode_error", "error": e, "functions": []});
    }
    let Some(img) = image else {
        return json!({"status": "unread_no_image", "functions": []});
    };
    let (start, end) = (
        ov.sinit_init.wrapping_sub(ov.ram_address),
        ov.sinit_init_end.wrapping_sub(ov.ram_address),
    );
    if ov.sinit_init < ov.ram_address || end > ov.ram_size || (end - start) % 4 != 0 {
        return json!({"status": "outside_image", "functions": []});
    }
    let Some(table) = img.get(start as usize..end as usize) else {
        return json!({"status": "outside_image", "functions": []});
    };
    // The table is NULL-terminated; most overlays carry only the terminator (no initializers).
    let funcs: Vec<Value> = table
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .take_while(|&ptr| ptr != 0)
        .map(|ptr| json!({"address": hex(ptr & !1), "thumb": ptr & 1 == 1}))
        .collect();
    let status = if funcs.is_empty() { "empty" } else { "read" };
    json!({"status": status, "functions": funcs})
}

fn overlay_doc(fs: &FileSystem, image: &[u8], processor: Processor) -> Value {
    let table = fs.overlays(processor);
    let rows: Vec<Value> = table
        .iter()
        .enumerate()
        .map(|(index, ov)| {
            let file = fs.file(ov.file_id as u16);
            let stored = fs.data(image, ov.file_id as u16).ok();
            // Compressed overlays are expanded as the loader does before their tables are read.
            let (ram_image, decode_error) = match (ov.is_compressed(), stored) {
                (true, Some(s)) => match backward::decode_overlay(
                    ov.compressed_size,
                    ov.ram_size,
                    s,
                    DEFAULT_MAX_OUTPUT,
                ) {
                    Ok(v) => (Some(v), None),
                    Err(e) => (None, Some(e.to_string())),
                },
                (_, s) => (s.map(<[u8]>::to_vec), None),
            };
            let decoded_size = if ov.is_compressed() {
                ram_image.as_ref().map(|v| json!(v.len())).unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            json!({
                "index": index, "id": ov.id, "file_id": ov.file_id,
                "ram_address": hex(ov.ram_address), "ram_size": ov.ram_size, "bss_size": ov.bss_size,
                "extent_end": hex(ov.ram_address.wrapping_add(ov.ram_size).wrapping_add(ov.bss_size)),
                "sinit_init": hex(ov.sinit_init), "sinit_init_end": hex(ov.sinit_init_end),
                "sinit": sinit_functions(ov, ram_image.as_deref(), decode_error.as_deref()),
                "compressed": ov.is_compressed(), "compressed_size": ov.compressed_size,
                "decoded_size": decoded_size, "decode_error": decode_error,
                "authenticated": ov.is_authenticated(), "flag": ov.flag,
                "file_start": file.map(|f| hex(f.start)), "file_end": file.map(|f| hex(f.end)),
            })
        })
        .collect();
    // Slots: overlays sharing a load address. Exclusions: any two whose [ram, ram+size+bss)
    // extents overlap cannot be resident at the same time.
    let mut slots: Vec<(u32, Vec<u32>)> = Vec::new();
    for ov in table {
        match slots.iter_mut().find(|(a, _)| *a == ov.ram_address) {
            Some((_, ids)) => ids.push(ov.id),
            None => slots.push((ov.ram_address, vec![ov.id])),
        }
    }
    slots.sort();
    let extent = |o: &OverlayEntry| {
        let s = u64::from(o.ram_address);
        (s, s + u64::from(o.ram_size) + u64::from(o.bss_size))
    };
    let mut exclusive = Vec::new();
    for (i, a) in table.iter().enumerate() {
        for b in &table[i + 1..] {
            let ((a0, a1), (b0, b1)) = (extent(a), extent(b));
            if a0 < b1 && b0 < a1 {
                exclusive.push(json!([a.id, b.id]));
            }
        }
    }
    json!({
        "processor": processor.label(),
        "count": table.len(),
        "overlays": rows,
        "slots": slots.iter().map(|(a, ids)| json!({"ram_address": hex(*a), "overlays": ids})).collect::<Vec<_>>(),
        "mutually_exclusive": exclusive,
    })
}

fn write(out: &Path, name: &str, text: &str) -> Result<(), String> {
    std::fs::write(out.join(name), text).map_err(|e| format!("{}: {e}", out.join(name).display()))
}

/// Write the static layer of `rom` into `out_dir`; the report's JSON is the manifest.
pub fn dump_static(rom: &str, out_dir: &str) -> Result<crate::Report, String> {
    let image = std::fs::read(rom).map_err(|e| format!("{rom}: {e}"))?;
    let out = Path::new(out_dir);
    std::fs::create_dir_all(out).map_err(|e| format!("{out_dir}: {e}"))?;
    let h = Header::parse(&image).map_err(|e| format!("{rom}: {e}"))?;
    let key = release_key(&h, &image);
    // The ARM9 static module may be stored packed (crt0 expands it with the backward codec).
    let arm9_static = match crate::code::arm9_module(&image, &h) {
        Ok(m) => json!({"compressed": m.compressed, "decoded_size": m.bytes.len(),
            "module_params_offset": m.module_params.map(|p| p.offset)}),
        Err(e) => json!({"compressed": true, "decode_error": e}),
    };
    let header = json!({
        "schema": SCHEMA, "release_key": key, "title": h.title, "game_code": h.game_code,
        "header_family": h.header_family(), "maker_code": h.maker_code, "revision": h.revision,
        "unit_code": h.unit_code, "capacity_bytes": h.capacity_bytes(), "image_bytes": image.len(),
        "arm9": {"rom_offset": hex(h.arm9.rom_offset), "entry": hex(h.arm9.entry), "ram_address": hex(h.arm9.ram_address), "size": h.arm9.size, "static": arm9_static},
        "arm7": {"rom_offset": hex(h.arm7.rom_offset), "entry": hex(h.arm7.entry), "ram_address": hex(h.arm7.ram_address), "size": h.arm7.size},
        "header_crc16_ok": h.header_crc16_ok, "logo_crc16_ok": h.logo_crc16_ok,
        "total_used_rom_size": h.total_used_rom_size, "banner_offset": hex(h.banner_offset),
    });
    write(
        out,
        "header.json",
        &serde_json::to_string_pretty(&header).unwrap_or_default(),
    )?;
    let (files_status, overlays) = match FileSystem::parse(&image) {
        Ok(fs) => {
            let mut lines = String::new();
            for f in fs.files() {
                let kind = match f.kind {
                    FileKind::Named => "file".to_string(),
                    FileKind::Overlay { processor, index } => {
                        format!("overlay-{}-{index}", processor.label())
                    }
                    FileKind::Unreferenced => "unreferenced".to_string(),
                };
                let row = json!({"id": f.id, "kind": kind, "path": f.display_path(), "start": hex(f.start), "end": hex(f.end), "size": f.len()});
                lines.push_str(&row.to_string());
                lines.push('\n');
            }
            write(out, "files.jsonl", &lines)?;
            let ov = json!({"schema": SCHEMA, "release_key": key,
                "arm9": overlay_doc(&fs, &image, Processor::Arm9), "arm7": overlay_doc(&fs, &image, Processor::Arm7)});
            (
                json!({"status": "ok", "files": fs.files().len(), "dirs": fs.dirs().len()}),
                ov,
            )
        }
        // The header parsed but the Nitro filesystem tables did not (e.g. a cheat-device cart whose
        // FAT region is erased flash): a valid cartridge without a standard filesystem.
        Err(e) => (
            json!({"status": "nonstandard", "error": e.to_string()}),
            json!({"schema": SCHEMA, "release_key": key, "filesystem": "nonstandard", "error": e.to_string()}),
        ),
    };
    write(
        out,
        "overlays.json",
        &serde_json::to_string_pretty(&overlays).unwrap_or_default(),
    )?;
    let manifest = json!({"schema": SCHEMA, "release_key": key, "producer": format!("ndskit {}", env!("CARGO_PKG_VERSION")), "filesystem": files_status});
    write(
        out,
        "manifest.json",
        &serde_json::to_string_pretty(&manifest).unwrap_or_default(),
    )?;
    Ok(crate::Report::new(String::new(), manifest))
}
