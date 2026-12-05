//! `export <file.nsbmd|.nsbtx> <out-dir> [textures.nsbtx ...]`
//!
//! Writes `<stem>__<texture>__<palette>.png` for every texture/palette pair (bound by a
//! material when the file has models, guessed otherwise) and `<stem>__<model>.glb` for
//! every model, binding textures from the file itself and then the extra `.nsbtx` files.
use nds_g3d::{G3dFile, TexSet};
use std::path::Path;

fn safe(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = Path::new(&args[1]);
    let out = Path::new(&args[2]);
    std::fs::create_dir_all(out).unwrap();
    let stem = path.file_stem().unwrap().to_string_lossy().to_string();
    let f = G3dFile::parse(&std::fs::read(path).unwrap()).expect("parse");
    let extra: Vec<G3dFile> = args[3..]
        .iter()
        .map(|p| G3dFile::parse(&std::fs::read(p).unwrap()).expect("parse textures"))
        .collect();
    let extra_sets: Vec<&TexSet> = extra.iter().filter_map(|g| g.textures()).collect();
    let bindings: Vec<_> = f
        .models()
        .map(|ms| {
            ms.models
                .iter()
                .flat_map(|m| m.materials.bindings())
                .collect()
        })
        .unwrap_or_default();
    let mut sets: Vec<&TexSet> = f.textures().into_iter().collect();
    sets.extend(extra_sets.iter().copied());
    for (si, t) in sets.iter().enumerate() {
        for (ti, pi, bound) in t.pairs(&bindings) {
            let tn = t.dict_tex.entries[ti].name.as_str_lossy();
            let pn = pi
                .map(|p| t.dict_pltt.entries[p].name.as_str_lossy())
                .unwrap_or_else(|| "direct".into());
            match t.decode(ti, pi) {
                Ok(d) => {
                    let png = formatkit_image::encode_png_rgba(
                        &d.image,
                        formatkit_image::PngEncodeOptions::STORED,
                        256 << 20,
                    )
                    .unwrap();
                    let name = format!(
                        "{stem}{}__{}__{}.png",
                        if si > 0 {
                            format!("_t{si}")
                        } else {
                            String::new()
                        },
                        safe(&tn),
                        safe(&pn)
                    );
                    std::fs::write(out.join(&name), png).unwrap();
                    println!(
                        "png\t{name}\t{}\t{}x{}\t{}",
                        t.texture(ti).unwrap().format().name(),
                        d.image.width,
                        d.image.height,
                        if bound { "bound" } else { "guessed" }
                    );
                }
                Err(e) => println!("skip\t{tn}\t{e}"),
            }
        }
    }
    if let Some(ms) = f.models() {
        for i in 0..ms.models.len() {
            let name = ms.dict.entries[i].name.as_str_lossy();
            let mut ext: Vec<&TexSet> = f.textures().into_iter().collect();
            ext.extend(extra_sets.iter().copied());
            let e = nds_g3d::gltf::export_model(&ms.models[i], &name, &ext).expect("export");
            let file = format!("{stem}__{}.glb", safe(&name));
            std::fs::write(out.join(&file), &e.glb).unwrap();
            println!(
                "glb\t{file}\t{} bytes\t{}",
                e.glb.len(),
                e.warnings.join("; ")
            );
        }
    }
}
