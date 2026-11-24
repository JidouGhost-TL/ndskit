//! Optional sweep over real samples: `NDS_G3D_ANIM_SAMPLES=<dir>` holding `BCA0/`,
//! `BTP0/`, `BTA0/`, `BMA0/`, `BVA0/` subdirectories of extracted files (never committed).
//!
//! Every file that parses must write back byte-identically and export to JSON (and glTF
//! for joint animations). Files the strict parser rejects are listed; the test fails if
//! they exceed `NDS_G3D_ANIM_MAX_REJECTS` (default 0) in total.

use nds_g3d_anim::{gltf, AnyAnim, Kind};

#[test]
fn corpus_round_trip() {
    let Ok(dir) = std::env::var("NDS_G3D_ANIM_SAMPLES") else {
        return;
    };
    let max_rejects: usize = std::env::var("NDS_G3D_ANIM_MAX_REJECTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let root = std::path::Path::new(&dir);
    let mut total_rejects = 0;
    let mut total_files = 0;
    for kind in Kind::ALL {
        let sig = String::from_utf8_lossy(&kind.signature()).into_owned();
        let Ok(rd) = std::fs::read_dir(root.join(&sig)) else {
            eprintln!("{sig}: no samples");
            continue;
        };
        let mut paths: Vec<_> = rd.map(|e| e.unwrap().path()).collect();
        paths.sort();
        let (mut ok, mut residue_files, mut residue_bytes, mut anims) = (0, 0, 0, 0);
        let mut rejects = Vec::new();
        for p in &paths {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            let data = std::fs::read(p).unwrap();
            let parsed = match AnyAnim::parse(&data) {
                Ok(a) => a,
                Err(e) => {
                    rejects.push(format!("{name}: {e}"));
                    continue;
                }
            };
            assert_eq!(parsed.kind(), kind, "{name}");
            let out = parsed
                .to_bytes()
                .unwrap_or_else(|e| panic!("{sig} {name}: write: {e}"));
            assert!(out == data, "{sig} {name}: write differs");
            let json = parsed.to_json();
            assert!(json["animations"]
                .as_array()
                .is_some_and(|a| a.len() == parsed.len()));
            if let AnyAnim::Joint(f) = &parsed {
                let (doc, _) = gltf::nsbca_to_gltf(f, &gltf::GltfOptions::default());
                assert_eq!(doc["asset"]["version"], "2.0");
            }
            ok += 1;
            anims += parsed.len();
            if !parsed.residue().is_empty() {
                residue_files += 1;
                residue_bytes += parsed.residue().len();
            }
        }
        eprintln!(
            "{sig}: {} files, {ok} byte-identical ({anims} animations), {} rejected; \
             residue in {residue_files} files ({residue_bytes} bytes)",
            paths.len(),
            rejects.len()
        );
        for r in &rejects {
            eprintln!("  rejected {r}");
        }
        total_rejects += rejects.len();
        total_files += paths.len();
    }
    assert!(
        total_files > 0,
        "NDS_G3D_ANIM_SAMPLES set but no samples found"
    );
    assert!(
        total_rejects <= max_rejects,
        "{total_rejects} files rejected (allowed {max_rejects})"
    );
}
