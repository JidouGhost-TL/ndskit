//! `ndskit` command line.
#![forbid(unsafe_code)]

mod assets;
mod dump;
mod rebuild;
mod save;
mod text;
mod unpack;

use std::path::Path;
use std::process::ExitCode;

use ndskit::fs::{FileKind, FileSystem, Processor, TreeNodeKind};
use ndskit::rom::{release_key, Header};

const USAGE: &str = "usage:
  ndskit info <rom.nds>
  ndskit ls <rom.nds> [--flat]
  ndskit extract <rom.nds> <outdir> [path]
  ndskit dump-static <rom.nds> <outdir>
  ndskit unpack-code <rom.nds> <outdir>
  ndskit decompress-overlay <rom.nds> <overlay-id> <out.bin> [--arm7]
  ndskit assets <rom.nds> <outdir> [--verify] [--jobs N] [--png-level 1-10] [--anim-frames] [--raw-all|--no-raw]
  ndskit text show <rom.nds> <path[#narc-member...]> [auto|bmg|gnal|strl|offtab[:enc]|text:<enc>]
  ndskit text glyphs <rom.nds> <font-path> <text>
  ndskit text patch <rom.nds> <out.nds> <plan.json> [--report report.json] [--allow-missing-glyphs]
  ndskit unpack-all <rom.nds> <dir>
  ndskit pack-all <dir> <out.nds> [--level 1|2] [--jobs N]
  ndskit rebuild <rom.nds> <dir> [--log <file.json>] [--jobs N] [--keep]
  ndskit save info|verify|get|set|fix <file.sav> [--map <field-map.json|dir>] ...";

/// `writeln!` into a `String` (infallible).
macro_rules! outln {
    ($out:expr, $($arg:tt)*) => {{
        use std::fmt::Write as _;
        let _ = writeln!($out, $($arg)*);
    }};
}

/// Write to stdout, treating a closed pipe (e.g. `| head`) as success.
fn emit(text: &str) -> Result<(), String> {
    use std::io::Write as _;
    match std::io::stdout().lock().write_all(text.as_bytes()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e.to_string()),
        _ => Ok(()),
    }
}

fn load(path: &str) -> Result<(Vec<u8>, FileSystem), String> {
    let image = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let fs = FileSystem::parse(&image).map_err(|e| format!("{path}: {e}"))?;
    Ok((image, fs))
}

fn ls(path: &str, flat: bool) -> Result<(), String> {
    let (_, fs) = load(path)?;
    let mut out = String::new();
    if flat {
        outln!(out, "id\tkind\tstart\tend\tsize\tpath");
        for f in fs.files() {
            let kind = match f.kind {
                FileKind::Named => "file".to_string(),
                FileKind::Overlay { processor, .. } => format!("overlay-{}", processor.label()),
                FileKind::Unreferenced => "unreferenced".to_string(),
            };
            outln!(
                out,
                "{}\t{kind}\t0x{:x}\t0x{:x}\t{}\t{}",
                f.id,
                f.start,
                f.end,
                f.len(),
                f.display_path()
            );
        }
        return emit(&out);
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
    emit(&out)
}

fn extract(path: &str, out_dir: &str, inner: Option<&str>) -> Result<(), String> {
    let (image, fs) = load(path)?;
    let out = Path::new(out_dir);
    let written = match inner {
        Some(p) => fs.extract_subtree(&image, p, out),
        None => fs.extract(&image, out),
    }
    .map_err(|e| e.to_string())?;
    emit(&format!("extracted {written} files to {out_dir}\n"))
}

fn info(path: &str) -> Result<(), String> {
    let image = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let h = Header::parse(&image).map_err(|e| format!("{path}: {e}"))?;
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
    outln!(out, "release key  {}", release_key(&h, &image));
    emit(&out)
}

fn decompress_overlay(path: &str, id: &str, out: &str, processor: Processor) -> Result<(), String> {
    let (image, fs) = load(path)?;
    let id: u32 = id.parse().map_err(|_| format!("bad overlay id {id:?}"))?;
    let ov = fs
        .overlays(processor)
        .iter()
        .find(|o| o.id == id)
        .ok_or_else(|| format!("no {} overlay {id}", processor.label()))?;
    let bytes = unpack::overlay_image(&fs, &image, ov)?;
    std::fs::write(out, &bytes).map_err(|e| format!("{out}: {e}"))?;
    emit(&format!(
        "overlay {id}: {} bytes at 0x{:08x}{}\n",
        bytes.len(),
        ov.ram_address,
        if ov.is_compressed() {
            " (expanded)"
        } else {
            ""
        }
    ))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [cmd, path] if cmd == "info" => info(path),
        [cmd, path] if cmd == "ls" => ls(path, false),
        [cmd, path, flag] if cmd == "ls" && flag == "--flat" => ls(path, true),
        [cmd, path, out] if cmd == "extract" => extract(path, out, None),
        [cmd, path, out, inner] if cmd == "extract" => extract(path, out, Some(inner)),
        [cmd, path, out] if cmd == "dump-static" => dump::dump_static(path, out),
        [cmd, path, out] if cmd == "unpack-code" => unpack::unpack_code(path, out),
        [cmd, path, id, out] if cmd == "decompress-overlay" => {
            decompress_overlay(path, id, out, Processor::Arm9)
        }
        [cmd, path, id, out, flag] if cmd == "decompress-overlay" && flag == "--arm7" => {
            decompress_overlay(path, id, out, Processor::Arm7)
        }
        [cmd, path, out, rest @ ..] if cmd == "assets" => assets::run(path, out, rest),
        [cmd, rest @ ..] if cmd == "text" => text::run(rest),
        [cmd, path, out] if cmd == "unpack-all" => rebuild::unpack_all(path, out),
        [cmd, dir, out, rest @ ..] if cmd == "pack-all" => rebuild::pack_all(dir, out, rest),
        [cmd, path, dir, rest @ ..] if cmd == "rebuild" => rebuild::rebuild(path, dir, rest),
        [cmd, rest @ ..] if cmd == "save" => save::run(rest),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("{msg}");
            ExitCode::FAILURE
        }
    }
}
