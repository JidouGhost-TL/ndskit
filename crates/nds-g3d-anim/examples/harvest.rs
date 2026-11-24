//! Corpus harvester (dev tool, never run in CI): walk one `.nds` image's file system,
//! expand tagged-compressed files and NARC members, and copy every G3D animation file
//! (`BCA0`/`BTP0`/`BTA0`/`BMA0`/`BVA0`) into `<out>/<SIG>/<sha256-prefix>.bin`.
//! Appends one tab-separated line per hit to `<out>/manifest.tsv`:
//! `sig  sha  game_code  path`.
//!
//! Usage: `cargo run --example harvest -- <image.nds> <out-dir>`

use std::io::Write;
use std::path::Path;

use nds_nitro::NitroFile;
use sha2::{Digest, Sha256};

const SIGS: [&[u8; 4]; 5] = [b"BCA0", b"BTP0", b"BTA0", b"BMA0", b"BVA0"];
const MAX_DEPTH: usize = 4;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let image = std::fs::read(&args[1]).expect("read image");
    let out = Path::new(&args[2]);
    let code = nds_rom::Header::parse(&image)
        .map(|h| h.game_code)
        .unwrap_or_else(|_| "????".into());
    let fs = match nds_fs::FileSystem::parse(&image) {
        Ok(fs) => fs,
        Err(e) => {
            eprintln!("{}: {e}", args[1]);
            return;
        }
    };
    let mut hits = Vec::new();
    for f in fs.files() {
        if f.is_overlay() {
            continue;
        }
        let Ok(data) = fs.data(&image, f.id) else {
            continue;
        };
        visit(data, &f.display_path(), 0, &mut hits);
    }
    let mut manifest = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out.join("manifest.tsv"))
        .expect("manifest");
    for (sig, path, bytes) in &hits {
        let sha = Sha256::digest(bytes);
        let hex: String = sha.iter().take(10).map(|b| format!("{b:02x}")).collect();
        let dir = out.join(sig);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{hex}.bin"));
        if !file.exists() {
            std::fs::write(&file, bytes).unwrap();
        }
        writeln!(manifest, "{sig}\t{hex}\t{code}\t{path}").unwrap();
    }
    eprintln!("{code}: {} hits", hits.len());
}

fn visit(data: &[u8], path: &str, depth: usize, hits: &mut Vec<(String, String, Vec<u8>)>) {
    if depth > MAX_DEPTH || data.len() < 16 {
        return;
    }
    if let Some(out) = nds_compress::probe(data, nds_compress::DEFAULT_MAX_OUTPUT) {
        if out.bytes.len() >= 16 {
            visit(&out.bytes, &format!("{path}#lz"), depth + 1, hits);
        }
        return;
    }
    let head: [u8; 4] = data[..4].try_into().unwrap();
    if SIGS.iter().any(|s| **s == head) {
        if let Ok(h) = nds_nitro::read_header(data) {
            let n = h.file_size as usize;
            if n >= 16 && n <= data.len() {
                hits.push((
                    String::from_utf8_lossy(&head).into_owned(),
                    path.to_string(),
                    data[..n].to_vec(),
                ));
            }
        }
        return;
    }
    if let Ok(narc) = NitroFile::parse_expecting(data, b"NARC") {
        let (Some(btaf), Some(gmif)) = (narc.block(b"BTAF"), narc.block(b"GMIF")) else {
            return;
        };
        let p = btaf.payload;
        if p.len() < 4 {
            return;
        }
        let n = u16::from_le_bytes([p[0], p[1]]) as usize;
        for i in 0..n {
            let o = 4 + i * 8;
            if o + 8 > p.len() {
                break;
            }
            let s = u32::from_le_bytes(p[o..o + 4].try_into().unwrap()) as usize;
            let e = u32::from_le_bytes(p[o + 4..o + 8].try_into().unwrap()) as usize;
            if s <= e && e <= gmif.payload.len() {
                visit(&gmif.payload[s..e], &format!("{path}/{i}"), depth + 1, hits);
            }
        }
    }
}
