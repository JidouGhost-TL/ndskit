//! Harvest NFTR font samples from a ROM image for corpus testing (never committed).
//!
//! `harvest <rom.nds|-> <rom-label> <out-dir>` reads the image (or stdin), walks the
//! cartridge filesystem, decompresses tagged streams, walks NARC members (FATB/FIMG), and
//! scans every resulting blob for an embedded NFTR file header. Each unique sample is
//! written to `<out-dir>/<sha256>.nftr`; one JSON line per hit goes to stdout.
use std::io::Read;

use sha2::{Digest, Sha256};

const MAX_DEPTH: usize = 3;

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

/// NARC members: FATB (`BTAF`) start/end pairs relative to the FIMG (`GMIF`) payload.
fn narc_members(data: &[u8]) -> Option<Vec<&[u8]>> {
    let file = nds_nitro::NitroFile::parse_expecting(data, b"NARC").ok()?;
    let fat = file.block(b"BTAF")?.payload;
    let img = file.block(b"GMIF")?.payload;
    let n = u16_at(fat, 0)? as usize;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let s = u32_at(fat, 4 + i * 8)? as usize;
        let e = u32_at(fat, 8 + i * 8)? as usize;
        out.push(img.get(s..e)?);
    }
    Some(out)
}

struct Hit {
    path: String,
    wrap: String,
    bytes: Vec<u8>,
}

fn scan(blob: &[u8], path: &str, wrap: &str, depth: usize, hits: &mut Vec<Hit>) {
    // Embedded NFTR headers anywhere in the blob.
    let mut i = 0;
    while i + 16 <= blob.len() {
        if &blob[i..i + 4] == b"RTFN" && u16_at(blob, i + 4) == Some(0xFEFF) {
            if let Some(size) = u32_at(blob, i + 8) {
                let size = size as usize;
                let framed = size >= 16
                    && i + size <= blob.len()
                    && nds_nitro::NitroFile::parse(&blob[i..i + size])
                        .is_ok_and(|f| f.blocks.first().is_some_and(|b| b.kind.is(b"FINF")));
                if framed {
                    hits.push(Hit {
                        path: path.to_string(),
                        wrap: if i == 0 {
                            wrap.to_string()
                        } else {
                            format!("{wrap}+embedded@{i:#x}")
                        },
                        bytes: blob[i..i + size].to_vec(),
                    });
                    i += size;
                    continue;
                }
            }
        }
        i += 4;
    }
    if depth >= MAX_DEPTH {
        return;
    }
    if let Some(members) = narc_members(blob) {
        for (k, m) in members.iter().enumerate() {
            scan(
                m,
                &format!("{path}#{k}"),
                &format!("{wrap}+narc"),
                depth + 1,
                hits,
            );
        }
        return;
    }
    if let Some(out) = nds_compress::probe(blob, nds_compress::DEFAULT_MAX_OUTPUT) {
        scan(
            &out.bytes,
            path,
            &format!("{wrap}+tag{:02x}", blob[0]),
            depth + 1,
            hits,
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [src, label, out_dir] = args.as_slice() else {
        eprintln!("usage: harvest <rom|-> <label> <out-dir>");
        std::process::exit(2);
    };
    let image = if src == "-" {
        let mut v = Vec::new();
        std::io::stdin().read_to_end(&mut v).expect("read stdin");
        v
    } else {
        std::fs::read(src).expect("read rom")
    };
    let fs = match nds_fs::FileSystem::parse(&image) {
        Ok(fs) => fs,
        Err(e) => {
            eprintln!("{label}: fs parse failed: {e}");
            return;
        }
    };
    std::fs::create_dir_all(out_dir).expect("mkdir");
    let mut hits = Vec::new();
    for f in fs.files() {
        let Ok(data) = fs.data(&image, f.id) else {
            continue;
        };
        scan(data, &f.display_path(), "raw", 0, &mut hits);
    }
    for h in hits {
        let sha = format!("{:x}", Sha256::digest(&h.bytes));
        let p = std::path::Path::new(out_dir).join(format!("{sha}.nftr"));
        if !p.exists() {
            std::fs::write(&p, &h.bytes).expect("write sample");
        }
        println!(
            "{}",
            serde_json::json!({"rom": label, "path": h.path, "wrap": h.wrap,
                "sha256": sha, "size": h.bytes.len()})
        );
    }
}
