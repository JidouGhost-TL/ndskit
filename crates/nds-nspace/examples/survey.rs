//! Parse, rewrite and decode every `BDL0` file in a directory:
//! `cargo run --release -p nds-nspace --example survey -- <dir>`.
use std::collections::BTreeMap;

use nds_nspace::{ModelFile, Textures};

fn main() {
    let dir = std::env::args().nth(1).expect("usage: survey <dir>");
    let mut c: BTreeMap<String, usize> = BTreeMap::new();
    let mut bump = |k: String| *c.entry(k).or_default() += 1;
    for f in std::fs::read_dir(&dir).unwrap().flatten() {
        let d = std::fs::read(f.path()).unwrap();
        match ModelFile::parse(&d) {
            Err(e) => bump(format!("reject:{e}")),
            Ok(m) => {
                bump(format!("version:{} exact:{}", m.version, m.to_bytes() == d));
                for x in &m.models {
                    if let Err(e) = x
                        .texture_bindings(m.version)
                        .and(x.palette_bindings(m.version))
                    {
                        bump(format!("bindings:{e}"));
                    }
                }
                match &m.textures {
                    None => bump("tex:none".into()),
                    Some(Textures::Raw { reason, .. }) => bump(format!("tex:raw {reason}")),
                    Some(Textures::Parsed(t)) => {
                        for (ti, pi, bound) in m.texture_pairs() {
                            match t.decode(ti, pi) {
                                Ok(_) => bump(format!("decode:ok bound:{bound}")),
                                Err(e) => bump(format!("decode:{e}")),
                            }
                        }
                    }
                }
            }
        }
    }
    for (k, v) in c {
        println!("{v:6} {k}");
    }
}
