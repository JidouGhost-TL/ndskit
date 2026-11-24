//! Parse and rewrite every file under the given directories; print a tally.
//!
//! `cargo run --release -p nds-objstream --example objstream_scan -- <dir>...`

use std::collections::BTreeMap;
use std::path::Path;

fn walk(p: &Path, out: &mut Vec<std::path::PathBuf>) {
    if p.is_dir() {
        for e in std::fs::read_dir(p).unwrap().flatten() {
            walk(&e.path(), out);
        }
    } else {
        out.push(p.to_path_buf());
    }
}

fn main() {
    let mut files = Vec::new();
    for a in std::env::args().skip(1) {
        walk(Path::new(&a), &mut files);
    }
    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
    for f in files {
        let d = std::fs::read(&f).unwrap();
        let key = match nds_objstream::Object::parse(&d) {
            Ok(None) => "not this family".to_string(),
            Ok(Some(o)) => {
                let j = o.to_json();
                let extra = match &o {
                    nds_objstream::Object::Tbls(t) => t.tile_data().err().map(|e| e.to_string()),
                    nds_objstream::Object::Bmp(b) => b.pixels().err().map(|e| e.to_string()),
                    _ => None,
                };
                let rt = if o.to_bytes() == d {
                    "roundtrip"
                } else {
                    "DIFFERS"
                };
                format!(
                    "{} {} {rt}{}",
                    o.kind().name(),
                    j["revision"],
                    extra
                        .map(|e| format!(" decode-error: {e}"))
                        .unwrap_or_default()
                )
            }
            Err(e) => {
                let k = format!("error {e}");
                if !tally.contains_key(&k) {
                    eprintln!("{}: {e}", f.display());
                }
                k
            }
        };
        *tally.entry(key).or_default() += 1;
    }
    for (k, v) in tally {
        println!("{v:8} {k}");
    }
}
