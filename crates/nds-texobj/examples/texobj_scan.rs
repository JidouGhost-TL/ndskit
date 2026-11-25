//! Parse and rewrite every file under the given directories; print a tally.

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
        if !nds_texobj::probe(&d) {
            *tally.entry("not recognized".into()).or_default() += 1;
            continue;
        }
        let name = String::from_utf8_lossy(nds_texobj::class_name(&d).unwrap()).into_owned();
        let key = match nds_texobj::TexFile::parse(&d) {
            Ok(t) if t.to_bytes() == d => format!("{name} roundtrip"),
            Ok(_) => format!("{name} DIFFERS"),
            Err(e) => {
                let k = format!("{name} error {e}");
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
