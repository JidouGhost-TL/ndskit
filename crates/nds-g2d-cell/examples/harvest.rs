//! Harvest NCER/NANR/NMCR/NMAR/NENR files from a ROM image into `<out>/<SIG>/`,
//! deduplicated by content hash, appending `sig hash path` lines to `<out>/manifest.tsv`.
//!
//! `cargo run --example harvest -- <rom.nds> <out-dir> <label>`

mod common;

use sha2::{Digest, Sha256};
use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let image = std::fs::read(&args[1]).expect("read rom");
    let out = std::path::Path::new(&args[2]);
    let label = &args[3];
    let mut manifest = String::new();
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for item in common::walk(&image) {
        let Some(sig) = common::sig(&item.data) else {
            continue;
        };
        let name = String::from_utf8_lossy(&sig).to_string();
        if !matches!(name.as_str(), "NCER" | "NANR" | "NMCR" | "NMAR" | "NENR") {
            continue;
        }
        let hash = hex(&Sha256::digest(&item.data)[..10]);
        let dir = out.join(&name);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{hash}.{}", name.to_lowercase()));
        if !file.exists() {
            std::fs::write(&file, &item.data).unwrap();
        }
        *counts.entry(name.clone()).or_default() += 1;
        manifest.push_str(&format!("{name}\t{hash}\t{label}\t{}\n", item.path));
    }
    let mut m = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out.join("manifest.tsv"))
        .unwrap();
    m.write_all(manifest.as_bytes()).unwrap();
    println!("{label}: {counts:?}");
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
