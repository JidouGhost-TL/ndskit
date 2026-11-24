//! Corpus survey (dev tool): round-trip every sample under `<dir>/<SIG>/*.bin`, tally
//! failures and model diagnostics, and optionally export JSON / glTF.
//!
//! Usage: `cargo run --release --example survey -- <samples-dir> [<export-dir>]`
//! (`EXPORT_MAX=<n>` caps the joint-animation exports, which are large).

use std::collections::BTreeMap;
use std::path::Path;

use nds_g3d_anim::bca::{RotTrack, ScaleTrack, TransTrack};
use nds_g3d_anim::bta::SrtValue;
use nds_g3d_anim::frame::FrameStep;
use nds_g3d_anim::{gltf, AnyAnim, Kind};

#[derive(Default)]
struct Tally {
    files: usize,
    ok: usize,
    failures: BTreeMap<String, Vec<String>>,
    residue_files: usize,
    residue_bytes: usize,
    notes: BTreeMap<String, usize>,
}

fn note(t: &mut Tally, k: impl Into<String>) {
    *t.notes.entry(k.into()).or_default() += 1;
}

fn last_interp_check(t: &mut Tally, what: &str, step: FrameStep, li: u32, nf: u16) {
    if step.documented_last_interp(nf) != li {
        note(t, format!("{what}: LAST_INTERP differs from documented"));
    } else {
        note(t, format!("{what}: LAST_INTERP as documented"));
    }
}

/// Attribute each residue byte to a known converter artifact.
fn classify_residue(t: &mut Tally, a: &AnyAnim) {
    let runs = &a.residue().runs;
    if runs.is_empty() {
        return;
    }
    // (start, end, label) windows, block-relative.
    let mut win: Vec<(usize, usize, &str)> = Vec::new();
    match a {
        AnyAnim::Joint(f) => {
            for ((_, off), an) in f.dict.entries.iter().zip(&f.anims) {
                let base = *off as usize;
                for tag in &an.tags {
                    if let Some(RotTrack::Anim { info, offset, idx }) = &tag.rot {
                        if info.step != FrameStep::One {
                            let s = base + *offset as usize + 2 * idx.len();
                            let pad = ((info.last_interp as u32 >> info.step.shift())
                                + info.step.step()) as usize;
                            let e = base + *offset as usize + 2 * pad.max(idx.len());
                            win.push((s, e, "rotation step padding"));
                        }
                    }
                }
                // Pool entries past the highest index the documented data references.
                let r3 = base + an.ofs_rot3 as usize + 6 * an.rot3.len();
                let r5 = base + an.ofs_rot5 as usize;
                if an.ofs_rot5 > an.ofs_rot3 {
                    win.push((r3, r5, "unreferenced rot3 entries"));
                }
                let r5e = r5 + 10 * an.rot5.len();
                win.push((r5e, r5e + 10 * 64, "unreferenced rot5 entries"));
            }
        }
        AnyAnim::TexSrt(f) => {
            // The converter lays anmData out material by material, element by element:
            // animated elements as their arrays, constant ones as one word holding the
            // value again (unreferenced, since the dictionary keeps the constant inline).
            for ((_, off), an) in f.dict.entries.iter().zip(&f.anims) {
                let base = *off as usize;
                let mut cur = base + 8 + an.dict.size();
                for elems in &an.elems {
                    for el in elems {
                        match &el.value {
                            SrtValue::Const(_) => {
                                win.push((cur, cur + 4, "constant duplicated in anmData"));
                                cur += 4;
                            }
                            SrtValue::Fx16 { offset, data } => {
                                cur = (base + *offset as usize + 2 * data.len() + 3) & !3
                            }
                            SrtValue::Fx32 { offset, data } => {
                                cur = base + *offset as usize + 4 * data.len()
                            }
                            SrtValue::Rot { offset, data } => {
                                cur = base + *offset as usize + 4 * data.len()
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }
    for (o, b) in runs {
        let (s, e) = (*o as usize, *o as usize + b.len());
        let label = win
            .iter()
            .find(|w| w.0 <= s && e <= w.1)
            .map_or("unexplained", |w| w.2);
        *t.notes
            .entry(format!("residue bytes: {label}"))
            .or_default() += b.len();
    }
}

fn diagnose(t: &mut Tally, a: &AnyAnim) {
    classify_residue(t, a);
    let frame = match a {
        AnyAnim::Joint(f) => &f.frame,
        AnyAnim::TexPattern(f) => &f.frame,
        AnyAnim::TexSrt(f) => &f.frame,
        AnyAnim::MatColor(f) => &f.frame,
        AnyAnim::Visibility(f) => &f.frame,
    };
    for b in &frame.extra {
        note(
            t,
            format!("extra block {}", String::from_utf8_lossy(&b.kind())),
        );
    }
    if !frame.filler.is_empty() {
        note(t, "file filler bytes outside blocks");
    }
    if frame.tail_len > 0 {
        note(t, "tail after last block");
    }
    note(t, format!("version {:#06x}", frame.header.version));
    let set_dict_ok = match a {
        AnyAnim::Joint(f) => f.dict.tree_is_canonical(),
        AnyAnim::TexPattern(f) => {
            f.dict.tree_is_canonical() && f.anims.iter().all(|x| x.dict.tree_is_canonical())
        }
        AnyAnim::TexSrt(f) => {
            f.dict.tree_is_canonical() && f.anims.iter().all(|x| x.dict.tree_is_canonical())
        }
        AnyAnim::MatColor(f) => {
            f.dict.tree_is_canonical() && f.anims.iter().all(|x| x.dict.tree_is_canonical())
        }
        AnyAnim::Visibility(f) => f.dict.tree_is_canonical(),
    };
    note(
        t,
        if set_dict_ok {
            "dict trees rebuild identically"
        } else {
            "dict tree differs from rebuild"
        },
    );
    match a {
        AnyAnim::Joint(f) => {
            for an in &f.anims {
                for (i, tag) in an.tags.iter().enumerate() {
                    if tag.node_id() as usize != i {
                        note(t, "bca: tag node id != tag index");
                    }
                    for tr in tag.trans.iter().flatten() {
                        if let TransTrack::Anim { info, .. } = tr {
                            last_interp_check(
                                t,
                                "bca trans",
                                info.step,
                                info.last_interp as u32,
                                an.num_frame,
                            );
                            note(
                                t,
                                format!("bca trans step {} fx16 {}", info.step.step(), info.fx16),
                            );
                        }
                    }
                    if let Some(RotTrack::Anim { info, .. }) = &tag.rot {
                        last_interp_check(
                            t,
                            "bca rot",
                            info.step,
                            info.last_interp as u32,
                            an.num_frame,
                        );
                        note(t, format!("bca rot step {}", info.step.step()));
                    }
                    for s in tag.scale.iter().flatten() {
                        if let ScaleTrack::Anim { info, .. } = s {
                            last_interp_check(
                                t,
                                "bca scale",
                                info.step,
                                info.last_interp as u32,
                                an.num_frame,
                            );
                        }
                    }
                }
                // Orthonormality of decoded rotations validates the rot3/rot5 decoding.
                for (k, r) in an.rot5.iter().enumerate() {
                    let m = r.matrix();
                    let row = |i: usize| {
                        (0..3)
                            .map(|j| (m[i * 3 + j] as f64 / 4096.0).powi(2))
                            .sum::<f64>()
                    };
                    let worst = (0..3).map(|i| (row(i) - 1.0).abs()).fold(0.0, f64::max);
                    note(
                        t,
                        if worst < 0.01 {
                            "bca rot5 orthonormal"
                        } else {
                            "bca rot5 NOT orthonormal"
                        },
                    );
                    if worst >= 0.01
                        && t.notes
                            .get("bca rot5 NOT orthonormal")
                            .copied()
                            .unwrap_or(0)
                            < 4
                    {
                        eprintln!("rot5[{k}] {:04x?} -> {m:?}", r.0);
                    }
                    let s = r.0[4] & 7;
                    note(t, format!("bca rot5 sign bits {s}"));
                }
                for r in &an.rot3 {
                    let m = r.matrix();
                    let row = |i: usize| {
                        (0..3)
                            .map(|j| (m[i * 3 + j] as f64 / 4096.0).powi(2))
                            .sum::<f64>()
                    };
                    let worst = (0..3).map(|i| (row(i) - 1.0).abs()).fold(0.0, f64::max);
                    note(
                        t,
                        if worst < 0.01 {
                            "bca rot3 orthonormal"
                        } else {
                            "bca rot3 NOT orthonormal"
                        },
                    );
                }
            }
        }
        AnyAnim::TexSrt(f) => {
            for an in &f.anims {
                if !an.tex_mtx_mode_documented() {
                    note(t, "bta texMtxMode outside 0-3");
                }
                for e in &an.elems {
                    for (i, el) in e.iter().enumerate() {
                        match &el.value {
                            SrtValue::Const(_) => note(t, format!("bta elem {i} const")),
                            SrtValue::Rot { data, .. } => {
                                last_interp_check(
                                    t,
                                    "bta",
                                    el.step,
                                    el.last_interp as u32,
                                    an.num_frame,
                                );
                                for w in data {
                                    let (s, c) = nds_g3d_anim::bta::sin_cos(*w);
                                    let n = ((s * s + c * c) as f64).sqrt() / 4096.0;
                                    note(
                                        t,
                                        if (n - 1.0).abs() < 0.01 {
                                            "bta rot unit"
                                        } else {
                                            "bta rot NOT unit"
                                        },
                                    );
                                }
                            }
                            _ => last_interp_check(
                                t,
                                "bta",
                                el.step,
                                el.last_interp as u32,
                                an.num_frame,
                            ),
                        }
                    }
                }
            }
        }
        AnyAnim::MatColor(f) => {
            for an in &f.anims {
                for e in &an.elems {
                    for el in e {
                        if !matches!(el.value, nds_g3d_anim::bma::MatCValue::Const(_)) {
                            last_interp_check(
                                t,
                                "bma",
                                el.step,
                                el.last_interp as u32,
                                an.num_frame,
                            );
                        }
                    }
                }
            }
        }
        AnyAnim::TexPattern(f) => {
            for an in &f.anims {
                for (_, e) in &an.dict.entries {
                    note(t, format!("btp entry flag {}", e.flag));
                }
            }
        }
        AnyAnim::Visibility(_) => {}
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = Path::new(&args[1]);
    let export = args.get(2).map(Path::new);
    let max_export: usize = std::env::var("EXPORT_MAX")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(usize::MAX);
    for kind in Kind::ALL {
        let sig = String::from_utf8_lossy(&kind.signature()).into_owned();
        let Ok(rd) = std::fs::read_dir(dir.join(&sig)) else {
            continue;
        };
        let mut paths: Vec<_> = rd.map(|e| e.unwrap().path()).collect();
        paths.sort();
        let mut t = Tally::default();
        let mut exported = 0usize;
        for p in &paths {
            t.files += 1;
            let data = std::fs::read(p).unwrap();
            let id = p.file_stem().unwrap().to_string_lossy().into_owned();
            let parsed = match AnyAnim::parse(&data) {
                Ok(a) => a,
                Err(e) => {
                    t.failures
                        .entry(format!("parse: {e}"))
                        .or_default()
                        .push(id);
                    continue;
                }
            };
            match parsed.to_bytes() {
                Ok(out) if out == data[..out.len().min(data.len())] && out.len() == data.len() => {
                    t.ok += 1
                }
                Ok(_) => t
                    .failures
                    .entry("write differs".into())
                    .or_default()
                    .push(id.clone()),
                Err(e) => t
                    .failures
                    .entry(format!("write: {e}"))
                    .or_default()
                    .push(id.clone()),
            }
            if !parsed.residue().is_empty() {
                t.residue_files += 1;
                t.residue_bytes += parsed.residue().len();
            }
            diagnose(&mut t, &parsed);
            if let Some(ex) = export {
                if kind != Kind::Joint || exported < max_export {
                    exported += 1;
                    let jd = ex.join("json").join(&sig);
                    std::fs::create_dir_all(&jd).unwrap();
                    std::fs::write(
                        jd.join(format!("{id}.json")),
                        serde_json::to_vec(&parsed.to_json()).unwrap(),
                    )
                    .unwrap();
                    if let AnyAnim::Joint(f) = &parsed {
                        let (doc, st) = gltf::nsbca_to_gltf(f, &gltf::GltfOptions::default());
                        if st.reflections > 0 {
                            note(&mut t, "gltf: files with reflected rotations");
                        }
                        if st.animations > 0 {
                            let gd = ex.join("gltf");
                            std::fs::create_dir_all(&gd).unwrap();
                            std::fs::write(
                                gd.join(format!("{id}.gltf")),
                                serde_json::to_vec(&doc).unwrap(),
                            )
                            .unwrap();
                        }
                    }
                }
            }
        }
        println!(
            "{sig}: {} files, {} byte-identical, {} failed; residue in {} files ({} bytes)",
            t.files,
            t.ok,
            t.files - t.ok,
            t.residue_files,
            t.residue_bytes
        );
        for (k, v) in &t.failures {
            println!(
                "  FAIL x{}: {k}  e.g. {}",
                v.len(),
                v[..v.len().min(3)].join(", ")
            );
        }
        for (k, v) in &t.notes {
            println!("  note {k}: {v}");
        }
    }
}
