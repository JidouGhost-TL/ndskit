//! Collect wave samples from one cartridge image.
//!
//! `harvest <image> <out-dir> <prefix> <cap>` writes loose SWAV/SWAR/STRM files and the
//! SWAR/STRM files inside every SDAT to `<out-dir>/{swav,swar,strm}/`, at most `<cap>`
//! per kind per image (spread evenly over what the image holds), and prints one TSV line
//! per sample: prefix, kind, origin, size. Tagged-compressed files are expanded first.

use std::collections::BTreeMap;
use std::path::Path;

use nds_fs::FileSystem;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let [_, image, out, prefix, cap] = &a[..] else {
        eprintln!("usage: harvest <image> <out-dir> <prefix> <cap>");
        std::process::exit(2);
    };
    let cap: usize = cap.parse().unwrap();
    let image = std::fs::read(image).unwrap();
    let fs = match FileSystem::parse(&image) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{prefix}: {e}");
            return;
        }
    };
    // kind -> [(origin, bytes)]
    let mut found: BTreeMap<&'static str, Vec<(String, Vec<u8>)>> = BTreeMap::new();
    for f in fs.files() {
        let Some(path) = &f.path else { continue };
        let Ok(raw) = fs.data(&image, f.id) else {
            continue;
        };
        let owned;
        let data: &[u8] = match nds_compress::probe(raw, nds_compress::DEFAULT_MAX_OUTPUT) {
            Some(o) => {
                owned = o.bytes;
                &owned
            }
            None => raw,
        };
        let kind = |d: &[u8]| -> Option<&'static str> {
            match d.get(0..4)? {
                b"SWAV" => Some("swav"),
                b"SWAR" => Some("swar"),
                b"STRM" => Some("strm"),
                _ => None,
            }
        };
        if let Some(k) = kind(data) {
            found
                .entry(k)
                .or_default()
                .push((path.clone(), data.to_vec()));
        } else if data.get(0..4) == Some(b"SDAT") {
            let Ok(sdat) = nds_snd::Sdat::parse(data) else {
                continue;
            };
            for (id, f) in sdat.files.iter().enumerate() {
                let bytes = &f.data[..];
                if let Some(k @ ("swar" | "strm")) = kind(bytes) {
                    found
                        .entry(k)
                        .or_default()
                        .push((format!("{path}#{id}"), bytes.to_vec()));
                }
            }
        }
    }
    for (kind, items) in found {
        let dir = Path::new(out).join(kind);
        std::fs::create_dir_all(&dir).unwrap();
        let n = items.len();
        let take = n.min(cap);
        for j in 0..take {
            let i = j * n / take;
            let (origin, bytes) = &items[i];
            let name = format!("{prefix}__{i:05}.{kind}");
            std::fs::write(dir.join(&name), bytes).unwrap();
            println!("{prefix}\t{kind}\t{origin}\t{}\t{name}", bytes.len());
        }
    }
}
