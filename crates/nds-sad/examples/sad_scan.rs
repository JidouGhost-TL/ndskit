//! Parse, rewrite and decode every file under the given directories; print a tally.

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
        if !nds_sad::probe(&d) {
            continue;
        }
        let key = match nds_sad::Sad::parse(&d) {
            Ok(s) => {
                let rt = if s.to_bytes() == d {
                    "roundtrip"
                } else {
                    "DIFFERS"
                };
                let dec = match s.decode() {
                    None => "opaque".to_string(),
                    Some(Ok(_)) => "decoded".to_string(),
                    Some(Err(e)) => format!("decode-error {e}"),
                };
                format!("{} rev{:02x} {rt} {dec}", s.codec_name(), s.revision())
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
