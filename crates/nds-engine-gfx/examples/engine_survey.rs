//! `engine_survey <root> [group…]`: parse every file under `<root>/<group>/<key>/`, write it
//! back, decode it, and print tallies per group (with the first failures).

use std::collections::BTreeMap;
use std::path::Path;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let root = Path::new(&a[1]);
    let groups: Vec<String> = if a.len() > 2 {
        a[2..].to_vec()
    } else {
        let mut g: Vec<String> = std::fs::read_dir(root)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        g.sort();
        g
    };
    for g in groups {
        let mut n = 0;
        let mut exact = 0;
        let mut decoded = 0;
        let mut fails: BTreeMap<String, (usize, String)> = BTreeMap::new();
        let mut atoms: BTreeMap<String, usize> = BTreeMap::new();
        let Ok(keys) = std::fs::read_dir(root.join(&g)) else {
            continue;
        };
        for k in keys.flatten() {
            for f in std::fs::read_dir(k.path()).unwrap().flatten() {
                let p = f.path();
                let d = std::fs::read(&p).unwrap();
                n += 1;
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                match nds_engine_gfx::survey::check_named(&g, &name, &d) {
                    Ok(r) => {
                        if r.exact {
                            exact += 1;
                        } else {
                            let e = fails.entry("roundtrip differs".into()).or_default();
                            e.0 += 1;
                            e.1 = p.display().to_string();
                        }
                        match r.decode {
                            Ok(()) => decoded += 1,
                            Err(e) => {
                                let x = fails.entry(format!("decode: {e}")).or_default();
                                x.0 += 1;
                                x.1 = p.display().to_string();
                            }
                        }
                        for at in r.atoms {
                            *atoms.entry(at).or_default() += 1;
                        }
                    }
                    Err(e) => {
                        let x = fails.entry(format!("parse: {e}")).or_default();
                        x.0 += 1;
                        x.1 = p.display().to_string();
                    }
                }
            }
        }
        println!("== {g}: files {n} exact {exact} decoded {decoded}");
        for (k, v) in atoms {
            println!("   atom {k}: {v}");
        }
        for (k, (c, p)) in fails.iter().take(25) {
            println!("   FAIL x{c} {k}  e.g. {p}");
        }
    }
}
