//! Optional sweep over real samples (never committed):
//!
//! - `NDS_SND_WAVE_SAMPLES=<dir>` with `swav/`, `swar/` and `strm/` subdirectories of loose
//!   files (named `<title>__<n>.<ext>`);
//! - `NDS_SND_WAVE_SDATS=<dir>` of `.sdat` files (named `<title>__<n>.sdat`), whose SWAR
//!   and STRM members are swept too.
//!
//! Per file: strict parse, byte-identical write, full decode, WAV export, and a
//! re-encode of the decoded samples (PCM must reproduce the bytes exactly; ADPCM
//! exactness is counted). Release mode is recommended:
//! `cargo test --release -p nds-snd-wave --test corpus -- --nocapture`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use nds_snd::Sdat;
use nds_snd_wave::{Strm, Swar, Swav, WaveFormat};

#[derive(Default)]
struct Tally {
    files: BTreeMap<&'static str, usize>,
    ok: BTreeMap<&'static str, usize>,
    titles: BTreeMap<&'static str, BTreeSet<String>>,
    waves: usize,
    formats: BTreeMap<String, usize>,
    reencode_checked: usize,
    reencode_exact: usize,
    reencode_adpcm_inexact: usize,
    failures: Vec<String>,
    /// Instrument previews rendered from SDAT banks (up to 8 PCM programs per bank).
    previews: usize,
    preview_samples: usize,
    /// Notes that could not be previewed, by reason (data, not failures).
    preview_skipped: BTreeMap<String, usize>,
}

enum Item {
    Path(&'static str, PathBuf),
    Sdat(PathBuf),
}

fn title_of(p: &Path) -> String {
    let n = p.file_name().unwrap().to_string_lossy();
    n.split("__").next().unwrap().to_string()
}

fn check(kind: &'static str, title: &str, origin: &str, bytes: &[u8], t: &Mutex<Tally>) {
    let r: Result<(usize, Vec<String>, Option<bool>), String> = (|| {
        let mut fmts = Vec::new();
        let reenc;
        let waves = match kind {
            "swav" => {
                let s = Swav::parse(bytes).map_err(|e| format!("parse: {e}"))?;
                if s.to_bytes() != bytes {
                    return Err("write differs".into());
                }
                s.wave.to_wav().map_err(|e| format!("wav: {e}"))?;
                let pcm = s.wave.decode().map_err(|e| e.to_string())?;
                let again =
                    nds_snd_wave::WaveData::encode(s.wave.param, &pcm, s.wave.adpcm_header());
                reenc = Some(again == s.wave);
                if !reenc.unwrap() && s.wave.param.format != WaveFormat::Adpcm {
                    return Err("PCM re-encode differs".into());
                }
                if again.decode().map_err(|e| e.to_string())? != pcm {
                    return Err("ADPCM re-encode decodes differently".into());
                }
                fmts.push(s.wave.param.format.label().to_string());
                1
            }
            "swar" => {
                let s = Swar::parse(bytes).map_err(|e| format!("parse: {e}"))?;
                if s.to_bytes() != bytes {
                    return Err("write differs".into());
                }
                let mut exact = true;
                for (i, w) in s.waves.iter().enumerate() {
                    w.to_wav().map_err(|e| format!("wave {i} wav: {e}"))?;
                    fmts.push(w.param.format.label().to_string());
                    let pcm = w.decode().map_err(|e| e.to_string())?;
                    let again = nds_snd_wave::WaveData::encode(w.param, &pcm, w.adpcm_header());
                    if again != *w {
                        if w.param.format != WaveFormat::Adpcm {
                            return Err(format!("wave {i}: PCM re-encode differs"));
                        }
                        if again.decode().map_err(|e| e.to_string())? != pcm {
                            return Err(format!("wave {i}: ADPCM re-encode decodes differently"));
                        }
                        exact = false;
                    }
                }
                reenc = Some(exact);
                s.waves.len()
            }
            "strm" => {
                let s = Strm::parse(bytes).map_err(|e| format!("parse: {e}"))?;
                if s.to_bytes() != bytes {
                    return Err("write differs".into());
                }
                s.to_wav().map_err(|e| format!("wav: {e}"))?;
                fmts.push(format!("{} x{}", s.head.format.label(), s.head.channels));
                if !s.head.rate_matches_timer() {
                    fmts.push("(rate field differs from timer)".into());
                }
                let pcm = s.decode().map_err(|e| e.to_string())?;
                let again = s.with_pcm(&pcm).map_err(|e| e.to_string())?;
                let exact = again.to_bytes() == bytes;
                if !exact && s.head.format != WaveFormat::Adpcm {
                    return Err("PCM re-encode differs".into());
                }
                if !exact && again.decode().map_err(|e| e.to_string())? != pcm {
                    return Err("ADPCM re-encode decodes differently".into());
                }
                reenc = Some(exact);
                1
            }
            _ => unreachable!(),
        };
        Ok((waves, fmts, reenc))
    })();
    let mut t = t.lock().unwrap();
    *t.files.entry(kind).or_default() += 1;
    match r {
        Ok((waves, fmts, reenc)) => {
            *t.ok.entry(kind).or_default() += 1;
            t.titles.entry(kind).or_default().insert(title.to_string());
            t.waves += waves;
            for f in fmts {
                *t.formats.entry(format!("{kind} {f}")).or_default() += 1;
            }
            if let Some(e) = reenc {
                t.reencode_checked += 1;
                if e {
                    t.reencode_exact += 1;
                } else {
                    t.reencode_adpcm_inexact += 1;
                }
            }
        }
        Err(e) => t.failures.push(format!("{kind} {origin}: {e}")),
    }
}

/// Render a short note on the first 8 PCM programs of every bank, at each region's
/// original key (or its lowest key when that is outside the region).
fn previews(sdat: &Sdat, origin: &str, tally: &Mutex<Tally>) {
    use nds_snd_wave::preview::{self, Note, PreviewError};
    let note = Note {
        hold_ms: 20.0,
        max_ms: 100.0,
        ..Note::default()
    };
    for bank_no in 0..sdat.info.banks.len() {
        let Some(bytes) = sdat.file_of(nds_snd::Section::Bank, bank_no) else {
            continue;
        };
        let Ok(bank) = nds_snd::Sbnk::parse(bytes) else {
            continue;
        };
        let mut done = 0;
        for (prg, inst) in bank.instruments.iter().enumerate() {
            let Some(&(lo, hi, _, param)) = inst
                .regions()
                .iter()
                .find(|r| r.2 == nds_snd::sbnk::INST_PCM)
            else {
                continue;
            };
            let key = if (lo..=hi).contains(&param.original_key) {
                param.original_key
            } else {
                lo
            };
            let r = preview::render_from_sdat(sdat, bank_no, prg, &Note { key, ..note });
            let mut t = tally.lock().unwrap();
            match r {
                Ok(p) => {
                    t.previews += 1;
                    t.preview_samples += p.samples.len();
                    if let Err(e) = p.to_wav() {
                        t.failures
                            .push(format!("preview {origin} bank {bank_no} prg {prg}: {e}"));
                    }
                }
                Err(PreviewError::Data(e)) => t
                    .failures
                    .push(format!("preview {origin} bank {bank_no} prg {prg}: {e}")),
                Err(e) => {
                    let k = match e {
                        PreviewError::NoWaveArchive { .. } => "wave archive slot not set",
                        PreviewError::NoWave { .. } => "wave index past archive end",
                        PreviewError::Unsupported { .. } => "unsupported kind",
                        _ => "no instrument",
                    };
                    *t.preview_skipped.entry(k.to_string()).or_default() += 1;
                }
            }
            done += 1;
            if done == 8 {
                break;
            }
        }
    }
}

#[test]
fn corpus_sweep() {
    let samples = std::env::var("NDS_SND_WAVE_SAMPLES").ok();
    let sdats = std::env::var("NDS_SND_WAVE_SDATS").ok();
    if samples.is_none() && sdats.is_none() {
        return;
    }
    let mut items = Vec::new();
    if let Some(dir) = &samples {
        for kind in ["swav", "swar", "strm"] {
            let d = Path::new(dir).join(kind);
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            let mut v: Vec<_> = rd.map(|e| e.unwrap().path()).collect();
            v.sort();
            items.extend(v.into_iter().map(|p| Item::Path(kind, p)));
        }
    }
    if let Some(dir) = &sdats {
        let mut v: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("sdat"))
            .collect();
        v.sort();
        items.extend(v.into_iter().map(Item::Sdat));
    }
    assert!(!items.is_empty(), "no samples found");
    let threads: usize = std::env::var("NDS_SND_WAVE_THREADS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(4);
    let tally = Mutex::new(Tally::default());
    let next = Mutex::new(0usize);
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| loop {
                let i = {
                    let mut n = next.lock().unwrap();
                    let i = *n;
                    *n += 1;
                    i
                };
                let Some(item) = items.get(i) else { break };
                match item {
                    Item::Path(kind, p) => {
                        let b = std::fs::read(p).unwrap();
                        check(kind, &title_of(p), &p.display().to_string(), &b, &tally);
                    }
                    Item::Sdat(p) => {
                        let b = std::fs::read(p).unwrap();
                        let title = title_of(p);
                        let sdat = match Sdat::parse(&b) {
                            Ok(s) => s,
                            Err(e) => {
                                tally
                                    .lock()
                                    .unwrap()
                                    .failures
                                    .push(format!("sdat {}: {e}", p.display()));
                                continue;
                            }
                        };
                        for (id, f) in sdat.files.iter().enumerate() {
                            let f = &f.data[..];
                            let kind = match f.get(0..4) {
                                Some(b"SWAR") => "swar",
                                Some(b"STRM") => "strm",
                                _ => continue,
                            };
                            check(kind, &title, &format!("{}#{id}", p.display()), f, &tally);
                        }
                        previews(&sdat, &p.display().to_string(), &tally);
                    }
                }
            });
        }
    });
    let t = tally.into_inner().unwrap();
    eprintln!("== nds-snd-wave corpus sweep");
    for (k, n) in &t.files {
        eprintln!(
            "{k}: {} / {n} parsed + byte-identical, {} titles",
            t.ok.get(k).copied().unwrap_or(0),
            t.titles.get(k).map_or(0, |s| s.len())
        );
    }
    eprintln!("waves decoded + exported: {}", t.waves);
    for (k, n) in &t.formats {
        eprintln!("  {k}: {n}");
    }
    eprintln!(
        "re-encode: {} checked, {} byte-exact, {} ADPCM decode-equivalent only",
        t.reencode_checked, t.reencode_exact, t.reencode_adpcm_inexact
    );
    if t.previews > 0 || !t.preview_skipped.is_empty() {
        eprintln!(
            "instrument previews: {} rendered ({} samples), skipped {:?}",
            t.previews, t.preview_samples, t.preview_skipped
        );
    }
    eprintln!("failures: {}", t.failures.len());
    for f in &t.failures {
        eprintln!("  {f}");
    }
    assert!(t.failures.is_empty(), "{} failures", t.failures.len());
}
