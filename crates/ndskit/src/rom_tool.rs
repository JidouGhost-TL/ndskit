//! Cartridge-image operations behind `ndskit info`, `archive list`, `archive extract`,
//! `rom secure-area` and `rom trim`.

use std::fmt::Write as _;
use std::path::Path;

use ndskit::fs::{FileKind, FileSystem, Processor, TreeNodeKind};
use ndskit::rom::{release_key, Header};
use serde_json::json;

use crate::Report;

type R<T> = Result<T, String>;

/// `writeln!` into a `String` (infallible).
macro_rules! outln {
    ($out:expr, $($arg:tt)*) => {{
        let _ = writeln!($out, $($arg)*);
    }};
}

fn read(path: &str) -> R<Vec<u8>> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

fn load(path: &str) -> R<(Vec<u8>, FileSystem)> {
    let image = read(path)?;
    let fs = FileSystem::parse(&image).map_err(|e| format!("{path}: {e}"))?;
    Ok((image, fs))
}

fn hex32(v: u32) -> String {
    format!("0x{v:08x}")
}

/// Whether `image` starts with a cartridge header whose header CRC-16 checks.
pub fn is_cartridge(image: &[u8]) -> bool {
    Header::parse(image).is_ok_and(|h| h.header_crc16_ok)
}

/// Header facts of a cartridge image.
pub fn info_bytes(image: &[u8]) -> R<Report> {
    let h = Header::parse(image).map_err(|e| e.to_string())?;
    let mut out = String::new();
    let ok = |b: bool| if b { "ok" } else { "BAD" };
    outln!(out, "title        {}", h.title);
    outln!(
        out,
        "game code    {} (family {})",
        h.game_code,
        h.header_family()
    );
    outln!(out, "maker        {}", h.maker_code);
    outln!(out, "revision     {}", h.revision);
    outln!(out, "unit code    0x{:02x}", h.unit_code);
    match h.capacity_bytes() {
        Some(c) => outln!(out, "capacity     {} MiB", c / (1024 * 1024)),
        None => outln!(out, "capacity     invalid shift {}", h.capacity_shift),
    }
    outln!(
        out,
        "arm9         entry 0x{:08x} ram 0x{:08x} size {}",
        h.arm9.entry,
        h.arm9.ram_address,
        h.arm9.size
    );
    outln!(
        out,
        "arm7         entry 0x{:08x} ram 0x{:08x} size {}",
        h.arm7.entry,
        h.arm7.ram_address,
        h.arm7.size
    );
    outln!(
        out,
        "header crc   0x{:04x} {}",
        h.header_crc16,
        ok(h.header_crc16_ok)
    );
    outln!(
        out,
        "logo crc     0x{:04x} {}",
        h.logo_crc16,
        ok(h.logo_crc16_ok)
    );
    let key = release_key(&h, image);
    outln!(out, "release key  {key}");
    let doc = json!({
        "format": "rom.header",
        "title": h.title, "game_code": h.game_code, "header_family": h.header_family(),
        "maker_code": h.maker_code, "revision": h.revision, "unit_code": h.unit_code,
        "capacity_shift": h.capacity_shift, "capacity_bytes": h.capacity_bytes(),
        "image_bytes": image.len(),
        "arm9": {"rom_offset": hex32(h.arm9.rom_offset), "entry": hex32(h.arm9.entry),
                 "ram_address": hex32(h.arm9.ram_address), "size": h.arm9.size},
        "arm7": {"rom_offset": hex32(h.arm7.rom_offset), "entry": hex32(h.arm7.entry),
                 "ram_address": hex32(h.arm7.ram_address), "size": h.arm7.size},
        "total_used_rom_size": h.total_used_rom_size,
        "header_crc16": h.header_crc16, "header_crc16_ok": h.header_crc16_ok,
        "logo_crc16": h.logo_crc16, "logo_crc16_ok": h.logo_crc16_ok,
        "release_key": key,
    });
    Ok(Report::new(out, doc))
}

/// [`info_bytes`] of the file at `path`.
pub fn info(path: &str) -> R<Report> {
    let image = read(path)?;
    info_bytes(&image).map_err(|e| format!("{path}: {e}"))
}

fn kind_label(kind: &FileKind) -> String {
    match kind {
        FileKind::Named => "file".to_string(),
        FileKind::Overlay { processor, .. } => format!("overlay-{}", processor.label()),
        FileKind::Unreferenced => "unreferenced".to_string(),
    }
}

/// The filesystem of a cartridge image: a name tree with sizes and overlays marked, or
/// with `flat` one tab-separated row per file. The report's JSON lists every file.
pub fn ls(path: &str, flat: bool) -> R<Report> {
    let (_, fs) = load(path)?;
    let rows: Vec<_> = fs
        .files()
        .iter()
        .map(|f| {
            json!({"id": f.id, "kind": kind_label(&f.kind), "start": f.start, "end": f.end,
                   "size": f.len(), "path": f.display_path()})
        })
        .collect();
    let doc = json!({"files": rows, "dirs": fs.dirs().len(),
        "arm9_overlays": fs.arm9_overlays.len(), "arm7_overlays": fs.arm7_overlays.len()});
    let mut out = String::new();
    if flat {
        outln!(out, "id\tkind\tstart\tend\tsize\tpath");
        for f in fs.files() {
            outln!(
                out,
                "{}\t{}\t0x{:x}\t0x{:x}\t{}\t{}",
                f.id,
                kind_label(&f.kind),
                f.start,
                f.end,
                f.len(),
                f.display_path()
            );
        }
        return Ok(Report::new(out, doc));
    }
    let tree = fs.tree();
    let width = tree
        .iter()
        .map(|n| 2 * n.depth + n.name.len() + 1)
        .max()
        .unwrap_or(1)
        .clamp(24, 64);
    let named = fs
        .files()
        .iter()
        .filter(|f| f.kind == FileKind::Named)
        .count();
    let overlays = fs.arm9_overlays.len() + fs.arm7_overlays.len();
    outln!(
        out,
        "/  ({named} files, {} directories, {overlays} overlays)",
        fs.dirs().len()
    );
    for node in &tree {
        let indent = "  ".repeat(node.depth);
        match node.kind {
            TreeNodeKind::Dir(_) => outln!(out, "{indent}{}/", node.name),
            TreeNodeKind::File(id) => {
                let size = fs.file(id).map(|f| f.len()).unwrap_or(0);
                let label = format!("{indent}{}", node.name);
                outln!(out, "{label:<width$} {size:>10}  #{id}");
            }
        }
    }
    for processor in [Processor::Arm9, Processor::Arm7] {
        let table = fs.overlays(processor);
        if table.is_empty() {
            continue;
        }
        outln!(out, "[overlays {}]", processor.label());
        for (index, ov) in table.iter().enumerate() {
            let size = fs.file(ov.file_id as u16).map(|f| f.len()).unwrap_or(0);
            let mut marks = String::new();
            if ov.is_compressed() {
                marks.push_str(&format!(" [compressed {}]", ov.compressed_size));
            }
            if ov.is_authenticated() {
                marks.push_str(" [auth]");
            }
            let label = format!("  overlay {index}");
            outln!(
                out,
                "{label:<width$} {size:>10}  #{}  ram 0x{:08x} +{} bss {}{marks}",
                ov.file_id,
                ov.ram_address,
                ov.ram_size,
                ov.bss_size
            );
        }
    }
    let loose: Vec<_> = fs
        .files()
        .iter()
        .filter(|f| f.kind == FileKind::Unreferenced)
        .collect();
    if !loose.is_empty() {
        outln!(out, "[unreferenced]");
        for f in loose {
            let label = format!("  file {}", f.id);
            outln!(out, "{label:<width$} {:>10}  #{}", f.len(), f.id);
        }
    }
    Ok(Report::new(out, doc))
}

/// Extract every file (or the subtree at `inner`) of a cartridge image into `out_dir`.
pub fn extract(path: &str, out_dir: &str, inner: Option<&str>) -> R<Report> {
    let (image, fs) = load(path)?;
    let out = Path::new(out_dir);
    let written = match inner {
        Some(p) => fs.extract_subtree(&image, p, out),
        None => fs.extract(&image, out),
    }
    .map_err(|e| e.to_string())?;
    Ok(Report::new(
        format!("extracted {written} files to {out_dir}\n"),
        json!({"files": written, "path": inner}),
    ))
}

/// The used length of a cartridge image: the header's "application final ROM offset".
/// Errors for images that carry a DSi extended region (non-zero unit code), whose data
/// continues past that offset.
pub fn used_len(image: &[u8]) -> R<usize> {
    let h = Header::parse(image).map_err(|e| e.to_string())?;
    if !h.header_crc16_ok {
        return Err("header CRC-16 does not match; refusing to trim".into());
    }
    if h.unit_code != 0 {
        return Err(format!(
            "unit code 0x{:02x}: images with an extended region are not trimmed",
            h.unit_code
        ));
    }
    let used = h.total_used_rom_size as usize;
    if used < ndskit::rom::HEADER_LEN || used > image.len() {
        return Err(format!(
            "used size 0x{used:x} lies outside the image (0x{:x} bytes)",
            image.len()
        ));
    }
    Ok(used)
}

/// Cut a cartridge image to its used length and write it to `out`. With `verify` the
/// written image is parsed again and every filesystem extent is checked to lie inside it.
pub fn trim(path: &str, out: &str, verify: bool) -> R<Report> {
    let image = read(path)?;
    let used = used_len(&image).map_err(|e| format!("{path}: {e}"))?;
    let trimmed = &image[..used];
    let removed = &image[used..];
    let fill = removed.first().copied();
    let uniform = removed.iter().all(|&b| Some(b) == fill);
    if !uniform {
        return Err(format!(
            "{path}: the {} bytes past the used length are not uniform padding",
            removed.len()
        ));
    }
    if verify {
        let fs = FileSystem::parse(trimmed).map_err(|e| format!("trimmed image: {e}"))?;
        if let Some(f) = fs.files().iter().find(|f| f.end as usize > used) {
            return Err(format!("file {} ends past the trimmed length", f.id));
        }
    }
    std::fs::write(out, trimmed).map_err(|e| format!("{out}: {e}"))?;
    let text = format!(
        "{} -> {} bytes ({} removed{})\n",
        image.len(),
        used,
        removed.len(),
        match fill {
            Some(b) => format!(", all 0x{b:02x}"),
            None => String::new(),
        }
    );
    let doc = json!({"input_bytes": image.len(), "output_bytes": used, "removed_bytes": removed.len(),
        "removed_uniform": uniform, "removed_fill": fill, "verified": verify});
    Ok(Report::new(text, doc))
}
