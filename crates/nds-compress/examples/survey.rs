//! Count files in each ROM that decode as a complete tagged stream (strict probe).
use std::collections::BTreeMap;

fn main() {
    let mut grand = BTreeMap::new();
    for path in std::env::args().skip(1) {
        let image = std::fs::read(&path).expect("read rom");
        let fs = nds_fs::FileSystem::parse(&image).expect("parse fs");
        let mut by = BTreeMap::new();
        let mut total = 0usize;
        for f in fs.files() {
            total += 1;
            let data = fs.data(&image, f.id).expect("file data");
            if let Some(out) = nds_compress::probe(data, nds_compress::DEFAULT_MAX_OUTPUT) {
                let _ = out;
                *by.entry(format!("0x{:02x}", data[0])).or_insert(0usize) += 1;
            }
        }
        let n: usize = by.values().sum();
        println!(
            "{:40} files={total:5} tagged={n:5} {by:?}",
            std::path::Path::new(&path)
                .file_name()
                .unwrap()
                .to_string_lossy()
        );
        for (k, v) in by {
            *grand.entry(k).or_insert(0usize) += v;
        }
    }
    println!("TOTAL tagged by method: {grand:?}");
}
