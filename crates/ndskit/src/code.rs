//! `ndskit code unpack` (`unpack-code`): write the executable modules of one cartridge image as they sit in
//! RAM after loading — the ARM9 static module expanded, every overlay expanded — plus a
//! `code.json` index (load addresses, sizes, compression), ready for import into a
//! disassembler.

use std::path::Path;

use ndskit::compress::backward;
use ndskit::compress::DEFAULT_MAX_OUTPUT;
use ndskit::fs::{FileSystem, OverlayEntry, Processor};
use ndskit::rom::{release_key, Binary, Header};
use serde_json::{json, Value};

const SCHEMA: &str = "ndskit.code-modules/1";

fn hex(v: u32) -> String {
    format!("0x{v:08x}")
}

/// The stored bytes of an ARM binary and the trailer bytes that follow it.
fn binary<'a>(image: &'a [u8], b: &Binary) -> Result<(&'a [u8], &'a [u8]), String> {
    let start = b.rom_offset as usize;
    let end = start + b.size as usize;
    let body = image
        .get(start..end)
        .ok_or_else(|| format!("binary at 0x{start:x}+{} lies outside the image", b.size))?;
    let trailer = image.get(end..(end + 12).min(image.len())).unwrap_or(&[]);
    Ok((body, trailer))
}

/// The ARM9 static module as it is after crt0 runs, with how it was obtained.
pub struct Arm9Module {
    pub bytes: Vec<u8>,
    pub compressed: bool,
    pub module_params: Option<backward::ModuleParams>,
}

pub fn arm9_module(image: &[u8], h: &Header) -> Result<Arm9Module, String> {
    let (body, trailer) = binary(image, &h.arm9)?;
    let params = backward::find_module_params(body, trailer, h.arm9.ram_address);
    let expanded = match &params {
        Some(p) => backward::decode_arm9(body, h.arm9.ram_address, p, DEFAULT_MAX_OUTPUT)
            .map_err(|e| format!("arm9: {e}"))?,
        None => None,
    };
    Ok(Arm9Module {
        compressed: expanded.is_some(),
        bytes: expanded.unwrap_or_else(|| body.to_vec()),
        module_params: params,
    })
}

/// One overlay's RAM image (expanded when its record is flagged compressed).
pub fn overlay_image(fs: &FileSystem, image: &[u8], ov: &OverlayEntry) -> Result<Vec<u8>, String> {
    let stored = fs
        .data(image, ov.file_id as u16)
        .map_err(|e| e.to_string())?;
    if ov.is_compressed() {
        backward::decode_overlay(ov.compressed_size, ov.ram_size, stored, DEFAULT_MAX_OUTPUT)
            .map_err(|e| format!("overlay {}: {e}", ov.id))
    } else {
        Ok(stored.to_vec())
    }
}

fn put(out: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let p = out.join(name);
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&p, bytes).map_err(|e| format!("{}: {e}", p.display()))
}

/// Write the RAM images of every code module of `rom` and `code.json` into `out_dir`; the
/// report's JSON is `code.json`, and it fails when any overlay did not expand.
pub fn unpack_code(rom: &str, out_dir: &str) -> Result<crate::Report, String> {
    let image = std::fs::read(rom).map_err(|e| format!("{rom}: {e}"))?;
    let h = Header::parse(&image).map_err(|e| format!("{rom}: {e}"))?;
    let out = Path::new(out_dir);
    let arm9 = arm9_module(&image, &h)?;
    put(out, "arm9.bin", &arm9.bytes)?;
    let (arm7, _) = binary(&image, &h.arm7)?;
    put(out, "arm7.bin", arm7)?;
    let mut overlays = Vec::new();
    let mut errors = Vec::new();
    if let Ok(fs) = FileSystem::parse(&image) {
        for processor in [Processor::Arm9, Processor::Arm7] {
            for ov in fs.overlays(processor) {
                let dir = match processor {
                    Processor::Arm9 => "overlay9",
                    Processor::Arm7 => "overlay7",
                };
                // Name by FAT file id, not by the table's overlay `id`: a title whose overlay
                // table holds two groups that each restart their id numbering (B6O*, BM8*)
                // would otherwise collide two entries on one path, so the second write
                // silently overwrites the first and the first entry's `code.json` row points
                // at the wrong bytes. `file_id` is the FAT id and is unique per table entry.
                let name = format!("{dir}/ov{:04}.bin", ov.file_id);
                match overlay_image(&fs, &image, ov) {
                    Ok(bytes) => {
                        put(out, &name, &bytes)?;
                        overlays.push(json!({
                            "processor": processor.label(), "id": ov.id, "file_id": ov.file_id,
                            "path": name, "ram_address": hex(ov.ram_address), "size": bytes.len(),
                            "bss_size": ov.bss_size, "compressed": ov.is_compressed(),
                            "compressed_size": ov.compressed_size,
                        }));
                    }
                    Err(e) => errors.push(Value::String(e)),
                }
            }
        }
    }
    let doc = json!({
        "schema": SCHEMA, "release_key": release_key(&h, &image),
        "arm9": {"path": "arm9.bin", "ram_address": hex(h.arm9.ram_address), "entry": hex(h.arm9.entry),
            "stored_size": h.arm9.size, "size": arm9.bytes.len(), "compressed": arm9.compressed,
            "module_params": arm9.module_params.map(|p| json!({"offset": p.offset,
                "static_end": hex(p.static_end), "compressed_end": hex(p.compressed_end)}))},
        "arm7": {"path": "arm7.bin", "ram_address": hex(h.arm7.ram_address), "entry": hex(h.arm7.entry), "size": h.arm7.size},
        "overlays": overlays,
        "errors": errors,
    });
    put(
        out,
        "code.json",
        serde_json::to_string_pretty(&doc)
            .unwrap_or_default()
            .as_bytes(),
    )?;
    let failure = doc["errors"]
        .as_array()
        .is_some_and(|e| !e.is_empty())
        .then(|| format!("{}", doc["errors"]));
    let mut report = crate::Report::new(String::new(), doc);
    report.failure = failure;
    Ok(report)
}

/// Expand overlay `id` of `processor` in `rom` and write its RAM image to `out`.
pub fn decompress_overlay(
    rom: &str,
    id: u32,
    out: &str,
    processor: Processor,
) -> Result<crate::Report, String> {
    let image = std::fs::read(rom).map_err(|e| format!("{rom}: {e}"))?;
    let fs = FileSystem::parse(&image).map_err(|e| format!("{rom}: {e}"))?;
    let ov = fs
        .overlays(processor)
        .iter()
        .find(|o| o.id == id)
        .ok_or_else(|| format!("no {} overlay {id}", processor.label()))?;
    let bytes = overlay_image(&fs, &image, ov)?;
    std::fs::write(out, &bytes).map_err(|e| format!("{out}: {e}"))?;
    let text = format!(
        "overlay {id}: {} bytes at 0x{:08x}{}\n",
        bytes.len(),
        ov.ram_address,
        if ov.is_compressed() {
            " (expanded)"
        } else {
            ""
        }
    );
    let doc = json!({"processor": processor.label(), "id": id, "size": bytes.len(),
        "ram_address": hex(ov.ram_address), "compressed": ov.is_compressed()});
    Ok(crate::Report::new(text, doc))
}
