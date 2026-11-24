//! Optional sweep over the harvested corpus (never committed).
//!
//! `NDS_MEDIA_CORPUS=<dir>` names a directory with `manifest.jsonl` (one JSON record per
//! occurrence: `release_key`, `path`, `sha1`, ...) and `objects/<sha1[..2]>/<sha1>`, as
//! written by ds-research `work/media-harvest/harvest.py`. Every distinct object whose
//! signature matches a container is parsed strictly, written back (must be byte-identical),
//! exported to JSON and, for WAVE and Ogg Vorbis, decoded to WAV.
//! `NDS_MEDIA_MAX_REJECTS=<n>` (default 0) allows `n` strict rejections in total.
//! Release mode is recommended:
//! `cargo test --release -p nds-media --test corpus -- --nocapture`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use nds_media::{probe, Kind, Media};

#[derive(Default)]
struct Row {
    files: usize,
    ok: usize,
    rejected: usize,
    mismatched: usize,
    occurrences: usize,
    titles: BTreeSet<String>,
    decoded: usize,
    decode_failed: usize,
}

#[test]
fn corpus() {
    let Ok(dir) = std::env::var("NDS_MEDIA_CORPUS") else {
        eprintln!("NDS_MEDIA_CORPUS not set; skipping");
        return;
    };
    let dir = PathBuf::from(dir);
    let max_rejects: usize = std::env::var("NDS_MEDIA_MAX_REJECTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let manifest = std::fs::read_to_string(dir.join("manifest.jsonl")).expect("manifest.jsonl");
    let mut occ: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for line in manifest.lines() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        let Some(h) = v["sha1"].as_str() else {
            continue;
        };
        let key = v["release_key"].as_str().unwrap_or("").to_string();
        let path = v["container_path"]
            .as_str()
            .or(v["path"].as_str())
            .unwrap_or("")
            .to_string();
        occ.entry(h.to_string()).or_default().push((key, path));
    }
    let mut rows: BTreeMap<Kind, Row> = BTreeMap::new();
    let mut rejects: Vec<String> = Vec::new();
    let mut variants: BTreeMap<String, usize> = BTreeMap::new();
    for (h, places) in &occ {
        let d = std::fs::read(dir.join("objects").join(&h[..2]).join(h)).unwrap();
        let Some(kind) = probe(&d) else { continue };
        let row = rows.entry(kind).or_default();
        row.files += 1;
        row.occurrences += places.len();
        for (k, _) in places {
            row.titles
                .insert(k.split('-').next().unwrap_or(k).to_string());
        }
        match Media::parse(&d) {
            Ok(Some(m)) => {
                if m.to_bytes() != d {
                    row.mismatched += 1;
                    rejects.push(format!(
                        "{} {} {}: write differs",
                        kind.name(),
                        places[0].0,
                        places[0].1
                    ));
                    continue;
                }
                row.ok += 1;
                let info = m.info();
                let tag = match &m {
                    Media::Mods(x) => format!(
                        "MODS {} codec {} tracks {}",
                        info["tag"].as_str().unwrap(),
                        x.audio_codec,
                        x.audio_tracks
                    ),
                    Media::Vx(x) => format!("VXDS tracks {}", x.audio_tracks),
                    Media::Adx(x) => format!(
                        "{} ch {} loop {}",
                        info["format"].as_str().unwrap(),
                        x.channels,
                        !info["loop"].is_null()
                    ),
                    Media::Bink(x) => {
                        format!("Bink{} tracks {}", x.revision as char, x.tracks.len())
                    }
                    Media::Ogg(x) => format!(
                        "Ogg {}",
                        x.streams()
                            .iter()
                            .map(|s| match s.codec {
                                nds_media::ogg::Codec::Vorbis { .. } => "Vorbis",
                                nds_media::ogg::Codec::Speex { .. } => "Speex",
                                _ => "other",
                            })
                            .collect::<Vec<_>>()
                            .join("+")
                    ),
                    Media::Riff(x) => match x.fmt() {
                        Some(f) => format!(
                            "RIFF WAVE {} {}-bit",
                            nds_media::Riff::codec_name(f.tag),
                            f.bits
                        ),
                        None => format!("RIFF {}", info["form"].as_str().unwrap()),
                    },
                    Media::Labels(_) => "label file".into(),
                };
                *variants.entry(tag).or_default() += 1;
                if let Some(w) = m.to_wav() {
                    match w {
                        Ok(_) => row.decoded += 1,
                        Err(e) => {
                            // MS-ADPCM etc. are listed, not decoded: only count real failures.
                            if !e.to_string().contains("is not decoded") {
                                row.decode_failed += 1;
                                rejects.push(format!(
                                    "{} {} {}: decode: {e}",
                                    kind.name(),
                                    places[0].0,
                                    places[0].1
                                ));
                            }
                        }
                    }
                }
            }
            Ok(None) => unreachable!(),
            Err(e) => {
                row.rejected += 1;
                rejects.push(format!(
                    "{} {} {}: {e}",
                    kind.name(),
                    places[0].0,
                    places[0].1
                ));
            }
        }
    }
    eprintln!(
        "{:<6} {:>7} {:>7} {:>8} {:>6} {:>7} {:>6} {:>7} {:>6}",
        "kind", "files", "ok", "rejected", "differ", "occur", "titles", "decoded", "decerr"
    );
    for (k, r) in &rows {
        eprintln!(
            "{:<6} {:>7} {:>7} {:>8} {:>6} {:>7} {:>6} {:>7} {:>6}",
            k.name(),
            r.files,
            r.ok,
            r.rejected,
            r.mismatched,
            r.occurrences,
            r.titles.len(),
            r.decoded,
            r.decode_failed
        );
    }
    for (v, n) in &variants {
        eprintln!("  {n:>6}  {v}");
    }
    for r in &rejects {
        eprintln!("REJECT {r}");
    }
    let mism: usize = rows.values().map(|r| r.mismatched + r.decode_failed).sum();
    let rej: usize = rows.values().map(|r| r.rejected).sum();
    assert_eq!(mism, 0, "write or decode failures");
    assert!(
        rej <= max_rejects,
        "{rej} rejections (allowed {max_rejects})"
    );
}
