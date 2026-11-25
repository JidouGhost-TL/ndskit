//! Parse, rewrite and decode every file of a harvest tree `<root>/<signature>/<file>`:
//! `cargo run --release -p nds-onyx --example survey -- <root>`.
//!
//! Prints per-signature counts of exact rewrites, rejections (with the first reasons),
//! layout variants and decode results.
use std::collections::BTreeMap;
use std::path::Path;

use nds_onyx::scene::Scene;
use nds_onyx::{gltf, render, Object};

#[derive(Default)]
struct T {
    files: usize,
    exact: usize,
    rejected: Vec<String>,
    mismatched: usize,
    variants: BTreeMap<String, usize>,
}

fn main() {
    let root = std::env::args().nth(1).expect("usage: survey <root>");
    let mut out: BTreeMap<String, T> = BTreeMap::new();
    let mut sigs: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    sigs.sort();
    for sig in sigs {
        let t = out.entry(sig.clone()).or_default();
        for f in std::fs::read_dir(Path::new(&root).join(&sig))
            .unwrap()
            .flatten()
        {
            let d = std::fs::read(f.path()).unwrap();
            t.files += 1;
            let r: Result<(Vec<u8>, Vec<String>), String> = if sig == "SE3B" {
                Scene::parse(&d)
                    .map(|s| {
                        (
                            s.to_bytes(),
                            vec![format!("blocks:{}", s.blocks.len().min(8))],
                        )
                    })
                    .map_err(|e| e.to_string())
            } else {
                Object::parse(&d)
                    .map(|o| {
                        let mut v = vec![format!("layout:{}", o.layout())];
                        match &o {
                            Object::Texels(x) => {
                                v.push(format!("format:{}", x.format));
                                if x.compressed() {
                                    v.push("compressed".into());
                                }
                                let r = if x.format == 5 {
                                    // without its palette index only the size is checked
                                    x.texels().map(|_| ())
                                } else {
                                    render::decode(x, None, None, 0).map(|_| ())
                                };
                                if let Err(e) = r {
                                    v.push(format!("decode-error:{e}"));
                                }
                            }
                            Object::Geometry(g) => match g.commands() {
                                Ok(c) => {
                                    let e = gltf::export(&[gltf::Part {
                                        name: "g".into(),
                                        commands: c,
                                        texture: None,
                                        color: None,
                                    }]);
                                    v.push(format!("tris>0:{}", e.triangles > 0));
                                    if !e.warnings.is_empty() {
                                        v.push("gx-warnings".into());
                                    }
                                }
                                Err(e) => v.push(format!("dl-error:{e}")),
                            },
                            Object::Mesh(m) => v.push(format!("parts:{}", m.parts.len().min(4))),
                            _ => {}
                        }
                        (o.to_bytes(), v)
                    })
                    .map_err(|e| e.to_string())
            };
            match r {
                Ok((b, v)) => {
                    if b == d {
                        t.exact += 1
                    } else {
                        t.mismatched += 1
                    }
                    for k in v {
                        let k = if k.len() > 60 { k[..60].to_string() } else { k };
                        *t.variants.entry(k).or_default() += 1;
                    }
                }
                Err(e) => t.rejected.push(format!("{}: {e}", f.path().display())),
            }
        }
    }
    for (sig, t) in &out {
        println!(
            "{sig}: files {} exact {} mismatched {} rejected {}",
            t.files,
            t.exact,
            t.mismatched,
            t.rejected.len()
        );
        for (k, n) in &t.variants {
            println!("    {k}: {n}");
        }
        for e in t.rejected.iter().take(4) {
            println!("    REJECT {e}");
        }
    }
}
