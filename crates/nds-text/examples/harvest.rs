//! `harvest <rom|-> <label> <out-dir>`: write every message resource (`MESGbmg1`),
//! `.STRL` and `GNAL` blob of a ROM (decompressed, NARC members included, deduplicated
//! by SHA-256) to `<out-dir>/<kind>/<sha16>.<kind>`; one JSON line per hit on stdout.
#[path = "common/walk.rs"]
mod walk;

use sha2::{Digest, Sha256};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [src, label, out] = a.as_slice() else {
        eprintln!("usage: harvest <rom|-> <label> <out-dir>");
        std::process::exit(2);
    };
    let image = walk::read_input(src);
    let key = nds_rom::Header::parse(&image)
        .map(|h| nds_rom::release_key(&h, &image))
        .unwrap_or_default();
    let Ok(blobs) = walk::blobs(&image) else {
        return;
    };
    for b in blobs {
        let kind = if nds_text::bmg::is_bmg(&b.data) {
            "bmg"
        } else if nds_text::strl::is_strl(&b.data) {
            "strl"
        } else if nds_text::gnal::is_gnal(&b.data) {
            "gnal"
        } else {
            continue;
        };
        let sha = format!("{:x}", Sha256::digest(&b.data));
        let dir = std::path::Path::new(out).join(kind);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{}.{kind}", &sha[..16]));
        if !p.exists() {
            std::fs::write(&p, &b.data).unwrap();
        }
        println!(
            "{}",
            serde_json::json!({"rom": label, "key": key, "path": b.path, "wrap": b.wrap,
                "kind": kind, "sha": &sha[..16], "size": b.data.len()})
        );
    }
}
