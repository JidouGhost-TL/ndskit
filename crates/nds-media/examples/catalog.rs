//! Build the per-title media catalog and the sample exports.
//!
//! `cargo run --release -p nds-media --example catalog -- <corpus dir> <out dir>`
//!
//! `<corpus dir>` holds `manifest.jsonl` and `objects/` (ds-research `media-harvest`).
//! Writes `<out>/catalog/<release_key>.json` (every media file of the title with its
//! container parameters), `<out>/catalog/index.json` (counts per title and kind) and
//! `<out>/samples/` (JSON for representative files of every variant, WAV for the decodable
//! ones, `index.tsv`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use nds_media::{Kind, Media};
use serde_json::{json, Value};

/// Kind, info JSON (or the parse error) and variant name of one object.
type Parsed = (Kind, Result<Value, String>, String);

fn variant(m: &Media) -> String {
    let i = m.info();
    match m {
        Media::Mods(x) => format!(
            "mods_{}_codec{}_tracks{}",
            i["tag"].as_str().unwrap(),
            x.audio_codec,
            x.audio_tracks
        ),
        Media::Vx(x) => format!("vx_tracks{}", x.audio_tracks),
        Media::Labels(_) => "labels".into(),
        Media::Adx(x) => format!(
            "{}_ch{}_{}",
            i["format"].as_str().unwrap().to_lowercase(),
            x.channels,
            if i["loop"].is_null() {
                "noloop"
            } else {
                "loop"
            }
        ),
        Media::Bink(x) => format!("bink_tracks{}", x.tracks.len()),
        Media::Ogg(x) => format!(
            "ogg_{}",
            x.streams()
                .iter()
                .map(|s| match s.codec {
                    nds_media::ogg::Codec::Vorbis { .. } => "vorbis",
                    nds_media::ogg::Codec::Speex { .. } => "speex",
                    _ => "other",
                })
                .collect::<Vec<_>>()
                .join("+")
        ),
        Media::Riff(x) => match x.fmt() {
            Some(f) => format!(
                "wave_{}_{}bit_ch{}",
                nds_media::Riff::codec_name(f.tag).to_lowercase(),
                f.bits,
                f.channels
            ),
            None => format!("riff_{}", i["form"].as_str().unwrap().trim().to_lowercase()),
        },
        Media::Fmv(x) => format!("fmv_tracks{}", x.tracks.len()),
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let corpus = PathBuf::from(&a[1]);
    let out = PathBuf::from(&a[2]);
    let cat_dir = out.join("catalog");
    let smp_dir = out.join("samples");
    std::fs::create_dir_all(&cat_dir).unwrap();
    std::fs::create_dir_all(&smp_dir).unwrap();
    let manifest = std::fs::read_to_string(corpus.join("manifest.jsonl")).unwrap();
    let recs: Vec<Value> = manifest
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .filter(|v: &Value| v["sha1"].is_string())
        .collect();

    // Parse every distinct object once.
    let mut parsed: BTreeMap<String, Option<Parsed>> = BTreeMap::new();
    let mut samples: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new(); // variant -> (sha1, label)
    for r in &recs {
        let h = r["sha1"].as_str().unwrap().to_string();
        if parsed.contains_key(&h) {
            continue;
        }
        let d = std::fs::read(corpus.join("objects").join(&h[..2]).join(&h)).unwrap();
        let entry = match nds_media::probe(&d) {
            None => None,
            Some(k) => match Media::parse(&d) {
                Ok(Some(m)) => {
                    let v = variant(&m);
                    let label = format!(
                        "{}{}",
                        r["release_key"].as_str().unwrap(),
                        r["path"].as_str().unwrap()
                    );
                    samples
                        .entry(v.clone())
                        .or_default()
                        .push((h.clone(), label));
                    Some((k, Ok(m.info()), v))
                }
                Ok(None) => None,
                Err(e) => Some((k, Err(e.to_string()), String::new())),
            },
        };
        parsed.insert(h, entry);
    }

    // Per-title catalogs.
    let mut by_title: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for r in &recs {
        by_title
            .entry(r["release_key"].as_str().unwrap().to_string())
            .or_default()
            .push(r);
    }
    let mut index = Vec::new();
    let mut totals: BTreeMap<&'static str, (usize, usize)> = BTreeMap::new();
    for (key, rs) in &by_title {
        let title = rs[0]["zip"]
            .as_str()
            .unwrap_or("")
            .rsplit('/')
            .next()
            .unwrap_or("")
            .trim_end_matches(".zip")
            .to_string();
        let mut media = Vec::new();
        let mut rejected = Vec::new();
        let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        for r in rs {
            let h = r["sha1"].as_str().unwrap();
            let Some(Some((k, res, _))) = parsed.get(h) else {
                continue;
            };
            let base = json!({
                "path": r["path"], "container_path": r["container_path"], "compression": r["compression"],
                "size": r["size"], "sha1": h, "kind": k.name(),
            });
            match res {
                Ok(info) => {
                    let mut e = base;
                    e["info"] = info.clone();
                    media.push(e);
                    *counts.entry(k.name()).or_default() += 1;
                    totals.entry(k.name()).or_default().0 += 1;
                }
                Err(err) => {
                    let mut e = base;
                    e["error"] = json!(err);
                    rejected.push(e);
                    totals.entry(k.name()).or_default().1 += 1;
                }
            }
        }
        if media.is_empty() && rejected.is_empty() {
            continue;
        }
        let doc = json!({
            "schema": "ndskit.nds-media.catalog/1",
            "release_key": key, "title": title, "counts": counts, "media": media, "rejected": rejected,
        });
        std::fs::write(
            cat_dir.join(format!("{key}.json")),
            serde_json::to_string_pretty(&doc).unwrap(),
        )
        .unwrap();
        index.push(json!({"release_key": key, "title": title, "counts": counts, "rejected": doc["rejected"].as_array().unwrap().len()}));
    }
    let totals_json: BTreeMap<_, _> = totals
        .iter()
        .map(|(k, (ok, rej))| (*k, json!({"occurrences": ok, "rejected": rej})))
        .collect();
    std::fs::write(
        cat_dir.join("index.json"),
        serde_json::to_string_pretty(
            &json!({"titles": index.len(), "totals": totals_json, "by_title": index}),
        )
        .unwrap(),
    )
    .unwrap();

    // Samples: the first two files of every variant.
    let mut tsv = String::from("variant\tfile\tsource\twav\tnote\n");
    for (v, list) in &samples {
        for (n, (h, label)) in list.iter().take(2).enumerate() {
            let d = std::fs::read(corpus.join("objects").join(&h[..2]).join(h)).unwrap();
            let m = Media::parse(&d).unwrap().unwrap();
            let stem = format!("{v}_{n}");
            std::fs::write(
                smp_dir.join(format!("{stem}.json")),
                serde_json::to_string_pretty(&m.info()).unwrap(),
            )
            .unwrap();
            let (wav, note) = match m.to_wav() {
                Some(Ok(w)) => {
                    let pcm: Vec<i16> = w[44..]
                        .chunks_exact(2)
                        .map(|c| i16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    let rms = (pcm.iter().map(|&s| (s as f64).powi(2)).sum::<f64>()
                        / pcm.len().max(1) as f64)
                        .sqrt();
                    let dif = pcm
                        .windows(2)
                        .map(|p| (p[1] as f64 - p[0] as f64).abs())
                        .sum::<f64>()
                        / pcm.len().max(2) as f64;
                    std::fs::write(smp_dir.join(format!("{stem}.wav")), &w).unwrap();
                    (
                        format!("{stem}.wav"),
                        format!("rms {rms:.0} mean|d| {dif:.0}"),
                    )
                }
                Some(Err(e)) => (String::new(), e.to_string()),
                None => (String::new(), "codec not decoded".into()),
            };
            tsv.push_str(&format!("{v}\t{stem}.json\t{label}\t{wav}\t{note}\n"));
        }
    }
    std::fs::write(smp_dir.join("index.tsv"), tsv).unwrap();
    eprintln!("{} titles; totals {:?}", index.len(), totals);
}
