//! Optional sweep over real files: `NDS_G3D_SAMPLES=<dir of .nsbmd/.nsbtx>` (never committed).
//!
//! For every file: strict parse, byte-identical write, every dictionary's patricia tree
//! equal to the rebuilt one and every name found through it, every texture decoded with
//! its bound/guessed palette, and every model evaluated to bind-pose geometry and glTF.
//! Prints counts; fails on any parse/round-trip failure.
use nds_g3d::sbc::SbcCmd;
use nds_g3d::{G3dFile, ResDict};
use std::collections::BTreeMap;

fn check_dict(d: &ResDict, stats: &mut BTreeMap<String, usize>) {
    *stats.entry("dicts".into()).or_default() += 1;
    if d.tree_is_canonical() {
        *stats.entry("dicts canonical tree".into()).or_default() += 1;
    }
    if d.entries
        .iter()
        .enumerate()
        .all(|(i, e)| d.find(&e.name) == Some(i))
    {
        *stats.entry("dicts all names found".into()).or_default() += 1;
    }
    *stats.entry(format!("dict dummy={}", d.dummy)).or_default() += 1;
}

#[test]
fn corpus_sweep() {
    let Ok(dir) = std::env::var("NDS_G3D_SAMPLES") else {
        return;
    };
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            matches!(
                p.extension().and_then(|e| e.to_str()),
                Some("nsbmd" | "nsbtx")
            )
        })
        .collect();
    paths.sort();
    assert!(
        !paths.is_empty(),
        "NDS_G3D_SAMPLES set but no samples found"
    );
    let mut stats: BTreeMap<String, usize> = BTreeMap::new();
    let mut failures = Vec::new();
    let mut titles = std::collections::BTreeSet::new();
    for path in &paths {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let ext = path.extension().unwrap().to_string_lossy().to_string();
        titles.insert(name.split("__").next().unwrap_or("").to_string());
        let data = std::fs::read(path).unwrap();
        *stats.entry(format!("{ext} files")).or_default() += 1;
        let f = match G3dFile::parse(&data) {
            Ok(f) => f,
            Err(e) => {
                failures.push(format!("{name}: parse: {e}"));
                continue;
            }
        };
        if f.write() != data {
            failures.push(format!("{name}: write differs"));
            continue;
        }
        *stats.entry(format!("{ext} round-trip ok")).or_default() += 1;
        if !f.trailing.is_empty() {
            *stats.entry("files with trailing bytes".into()).or_default() += 1;
        }
        if let Some(ms) = f.models() {
            check_dict(&ms.dict, &mut stats);
            for m in &ms.models {
                *stats.entry("models".into()).or_default() += 1;
                for d in [
                    &m.nodes.dict,
                    &m.materials.dict,
                    &m.materials.dict_tex_to_mat,
                    &m.materials.dict_pltt_to_mat,
                    &m.shapes.dict,
                ] {
                    check_dict(d, &mut stats);
                }
                if !m.evp.is_empty() {
                    *stats
                        .entry("models with envelope matrices".into())
                        .or_default() += 1;
                }
                *stats
                    .entry(format!("scalingRule {}", m.info.scaling_rule))
                    .or_default() += 1;
                *stats
                    .entry(format!("texMtxMode {}", m.info.tex_mtx_mode))
                    .or_default() += 1;
                for c in &m.sbc.commands {
                    let k = match c {
                        SbcCmd::Nop { .. } => "NOP",
                        SbcCmd::Ret { .. } => "RET",
                        SbcCmd::Node { .. } => "NODE",
                        SbcCmd::Mtx { .. } => "MTX",
                        SbcCmd::Mat { .. } => "MAT",
                        SbcCmd::Shp { .. } => "SHP",
                        SbcCmd::NodeDesc { .. } => "NODEDESC",
                        SbcCmd::Billboard { y_only: false, .. } => "BB",
                        SbcCmd::Billboard { y_only: true, .. } => "BBY",
                        SbcCmd::NodeMix { .. } => "NODEMIX",
                        SbcCmd::CallDl { .. } => "CALLDL",
                        SbcCmd::PosScale { .. } => "POSSCALE",
                        SbcCmd::EnvMap { .. } => "ENVMAP",
                        SbcCmd::PrjMap { .. } => "PRJMAP",
                    };
                    *stats.entry(format!("sbc {k}")).or_default() += 1;
                }
                for n in &m.nodes.nodes {
                    if matches!(n.rot, Some(nds_g3d::model::NodeRot::Pivot { .. })) {
                        *stats.entry("nodes with pivot rotation".into()).or_default() += 1;
                    }
                }
                for s in &m.shapes.shapes {
                    *stats.entry("shapes".into()).or_default() += 1;
                    for p in &s.dl.packets {
                        if p.pad {
                            *stats.entry("dl packets with pad word".into()).or_default() += 1;
                        }
                    }
                }
                match nds_g3d::scene::evaluate(m) {
                    Ok(sc) => {
                        *stats.entry("models evaluated".into()).or_default() += 1;
                        *stats.entry("triangles".into()).or_default() += sc.triangle_count();
                        if sc.warnings.is_empty() {
                            *stats
                                .entry("models evaluated without warnings".into())
                                .or_default() += 1;
                        }
                        for w in &sc.warnings {
                            *stats.entry(format!("warning: {}", w.kind())).or_default() += 1;
                        }
                        // rest pose check: world(node) · invM(node) should be the identity
                        for (i, e) in m.evp.iter().enumerate() {
                            let Some(w) = sc.node_world[i] else { continue };
                            let inv: Vec<f64> = e.inv_m.iter().map(|&x| nds_g3d::fx32(x)).collect();
                            let r = nds_g3d::scene::mul(&w, &nds_g3d::scene::from_rowvec43(&inv));
                            let err = (0..16)
                                .map(|k| {
                                    (r[k / 4][k % 4] - if k / 4 == k % 4 { 1.0 } else { 0.0 }).abs()
                                })
                                .fold(0.0, f64::max);
                            let k = if err < 0.05 {
                                "envelope nodes world*invM ~ I"
                            } else {
                                "envelope nodes world*invM off"
                            };
                            *stats.entry(k.into()).or_default() += 1;
                        }
                    }
                    Err(e) => failures.push(format!("{name}: evaluate: {e}")),
                }
            }
            match nds_g3d::gltf::export_file(&f, None, 0) {
                Ok(g) => {
                    if !g.glb.is_empty() {
                        *stats.entry("glTF exports".into()).or_default() += 1;
                    }
                }
                Err(e) => failures.push(format!("{name}: gltf: {e}")),
            }
        }
        if let Some(t) = f.textures() {
            check_dict(&t.dict_tex, &mut stats);
            check_dict(&t.dict_pltt, &mut stats);
            for (k, g) in t.gaps.iter().enumerate() {
                if !g.is_empty() {
                    *stats.entry(format!("tex gap {k} non-empty")).or_default() += 1;
                }
            }
            for i in 0..t.num_textures() {
                let p = t.texture(i).unwrap();
                *stats
                    .entry(format!("texture {}", p.format().name()))
                    .or_default() += 1;
            }
            let bindings: Vec<_> = f
                .models()
                .map(|ms| {
                    ms.models
                        .iter()
                        .flat_map(|m| m.materials.bindings())
                        .collect()
                })
                .unwrap_or_default();
            for (ti, pi, bound) in t.pairs(&bindings) {
                *stats
                    .entry(format!(
                        "png pairs {}",
                        if bound { "bound" } else { "guessed" }
                    ))
                    .or_default() += 1;
                match t.decode(ti, pi) {
                    Ok(d) => {
                        if formatkit_codec::encode_rgba_png(&d.image, 256 << 20).is_ok() {
                            *stats.entry("png pairs decoded".into()).or_default() += 1;
                        }
                        if d.missing_colors > 0 {
                            *stats
                                .entry("png pairs with colors past palette data".into())
                                .or_default() += 1;
                        }
                    }
                    Err(e) => failures.push(format!("{name}: texture {ti}: {e}")),
                }
            }
        }
    }
    *stats
        .entry("file-name prefixes (titles)".into())
        .or_default() = titles.len();
    for (k, v) in &stats {
        println!("{k:50} {v}");
    }
    for f in &failures {
        println!("FAIL {f}");
    }
    assert!(failures.is_empty(), "{} failures", failures.len());
}
