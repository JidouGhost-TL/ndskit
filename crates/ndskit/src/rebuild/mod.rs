//! `ndskit unpack-all`, `ndskit pack-all` and `ndskit rebuild`: take a cartridge image
//! apart down to decoded objects and put it back together from the parts.
//!
//! `unpack-all <rom> <dir>` writes `<dir>/manifest.json` and `<dir>/parts/`.
//! `pack-all <dir> <out.nds> [--level 1|2]` reads only those. `rebuild <rom> <dir>`
//! runs both levels and compares each result with the input (SHA-256, first differing
//! offset and the region that owns it), writing a JSON log.

mod model;
mod pack;
mod store;
mod unpack;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::{json, Value};

use pack::{Level, PackStats, Packer, Reenc};
use store::{read_part, sha256, Parts};

fn secs(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1000.0).round() / 1000.0
}

/// Unpack `image` into `dir`; returns the manifest's statistics block.
fn unpack_into(image: &[u8], dir: &Path) -> Result<Value, String> {
    let t0 = Instant::now();
    let mut parts = Parts::create(&dir.join("parts"))?;
    let mut u = unpack::Unpacker::new(&mut parts);
    let rom = u.rom(image, "", 0)?;
    let s = u.stats;
    let stats = json!({
        "regions": s.regions, "leaves": s.leaves, "leaf_bytes": s.leaf_bytes,
        "compressed": s.compressed, "narc": s.narc, "narc_explicit": s.narc_explicit,
        "sdat": s.sdat, "sdat_explicit": s.sdat_explicit, "concat": s.concat, "roms": s.roms,
        "raw_gaps": s.raw_gaps, "raw_gap_bytes": s.raw_gap_bytes,
        "fallbacks": s.fallbacks, "parse_errors": s.parse_errors,
        "parts": parts.files, "part_bytes": parts.bytes,
    });
    let manifest = json!({
        "schema": model::SCHEMA,
        "producer": format!("ndskit-cli {}", env!("CARGO_PKG_VERSION")),
        "source": {"sha256": sha256(image), "bytes": image.len()},
        "rom": rom,
        "stats": stats,
    });
    let text = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("manifest.json"), &text).map_err(|e| e.to_string())?;
    let mut stats = manifest["stats"].clone();
    stats["manifest_bytes"] = json!(text.len());
    stats["sec"] = json!(secs(t0));
    Ok(stats)
}

/// Every re-encodable leaf: part id → (name, signature override).
fn leaves(v: &Value, out: &mut HashMap<String, (String, Option<String>)>) {
    match v {
        Value::Object(o) => {
            if o.get("kind").and_then(Value::as_str) == Some("leaf")
                && o.get("code").and_then(Value::as_bool) != Some(true)
            {
                if let Some(p) = o.get("part").and_then(Value::as_str) {
                    let name = o
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let sig = o.get("sig").and_then(Value::as_str).map(str::to_owned);
                    out.entry(p.to_string()).or_insert((name, sig));
                }
            }
            for (_, c) in o {
                leaves(c, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|c| leaves(c, out)),
        _ => {}
    }
}

/// Re-encode every leaf in parallel; also returns the objects that took over a second.
/// Workers read their part from disk and keep a rewritten object's bytes only when they
/// differ from the stored ones, so at most `jobs` inputs are in memory at once.
fn reencode_all(
    manifest: &Value,
    parts: &Parts,
    jobs: usize,
) -> Result<(HashMap<String, Reenc>, Vec<Value>), String> {
    let mut want = HashMap::new();
    leaves(&manifest["rom"], &mut want);
    let mut work = Vec::with_capacity(want.len());
    for (sha, (name, sig)) in want {
        let len = parts.len_of(&sha);
        work.push((sha, name, sig, len));
    }
    // Largest first, for balance.
    work.sort_by_key(|w| std::cmp::Reverse(w.3));
    let root = parts.root().to_path_buf();
    let next = AtomicUsize::new(0);
    let out = Mutex::new(HashMap::with_capacity(work.len()));
    let slow = Mutex::new(Vec::new());
    let failed = Mutex::new(None);
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    std::thread::scope(|s| {
        for _ in 0..jobs.clamp(1, 64).min(work.len().max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some((sha, name, sig, _)) = work.get(i) else {
                    break;
                };
                let data = match read_part(&root, sha) {
                    Ok(d) => d,
                    Err(e) => {
                        failed.lock().unwrap().get_or_insert(e);
                        break;
                    }
                };
                let t = Instant::now();
                let r = crate::assets::reencode(name, sig.as_deref(), &data);
                let dt = t.elapsed().as_secs_f64();
                if dt > 1.0 {
                    slow.lock()
                        .unwrap()
                        .push(json!({"name": name, "format": r.format,
                        "bytes": data.len(), "sec": (dt * 10.0).round() / 10.0}));
                }
                let same = r.written.as_deref() == Some(data.as_slice());
                out.lock().unwrap().insert(
                    sha.clone(),
                    Reenc {
                        format: if r.decoder.is_some() {
                            r.format
                        } else {
                            "(unsupported)".into()
                        },
                        written: if same { None } else { r.written },
                        same,
                        note: r.note,
                    },
                );
            });
        }
    });
    std::panic::set_hook(prev);
    if let Some(e) = failed.into_inner().unwrap() {
        return Err(e);
    }
    Ok((out.into_inner().unwrap(), slow.into_inner().unwrap()))
}

/// Pack `dir` at `level`.
fn pack_from(dir: &Path, level: Level, jobs: usize) -> Result<(Vec<u8>, PackStats, Value), String> {
    let t0 = Instant::now();
    let text = std::fs::read(dir.join("manifest.json")).map_err(|e| format!("manifest: {e}"))?;
    let manifest: Value = serde_json::from_slice(&text).map_err(|e| format!("manifest: {e}"))?;
    if manifest["schema"] != model::SCHEMA {
        return Err(format!(
            "manifest schema {} is not {}",
            manifest["schema"],
            model::SCHEMA
        ));
    }
    let mut parts = Parts::open(&dir.join("parts"));
    let mut timing = json!({});
    let reenc = if level == Level::Two {
        let t = Instant::now();
        let (r, slow) = reencode_all(&manifest, &parts, jobs)?;
        timing["reencode_sec"] = json!(secs(t));
        timing["slow_objects"] = json!(slow);
        r
    } else {
        HashMap::new()
    };
    let mut p = Packer::new(&mut parts, level).with_reencoded(Arc::new(reenc));
    let image = p.rom(&manifest["rom"])?;
    timing["sec"] = json!(secs(t0));
    Ok((image, p.stats, timing))
}

/// Default worker count: the available parallelism, at most 4.
pub fn default_jobs() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(4)
}

/// Take `rom` apart into `dir` (`manifest.json` and `parts/`); the report is the
/// statistics block.
pub fn unpack_all(rom: &str, dir: &str) -> Result<crate::Report, String> {
    let image = std::fs::read(rom).map_err(|e| format!("{rom}: {e}"))?;
    let stats = unpack_into(&image, Path::new(dir))?;
    Ok(crate::Report::pretty(stats))
}

/// Build an image from an `unpack_all` directory at `level` (1 or 2) and write it to `out`.
pub fn pack_all(dir: &str, out: &str, level: u8, jobs: usize) -> Result<crate::Report, String> {
    let level = match level {
        1 => Level::One,
        2 => Level::Two,
        l => return Err(format!("--level {l}: must be 1 or 2")),
    };
    let (image, stats, timing) = pack_from(Path::new(dir), level, jobs)?;
    std::fs::write(out, &image).map_err(|e| format!("{out}: {e}"))?;
    let summary = json!({"level": if level == Level::One {1} else {2}, "sha256": sha256(&image),
        "bytes": image.len(), "timing": timing, "stats": stats_json(&stats, level)});
    Ok(crate::Report::pretty(summary))
}

fn stats_json(s: &PackStats, level: Level) -> Value {
    let mut v = json!({"notes": s.notes});
    if level == Level::One {
        v["inner_checks"] = json!(s.inner_checks);
        v["inner_mismatches"] = json!(s.inner_mismatches);
        return v;
    }
    v["formats"] = s
        .formats
        .iter()
        .map(|(k, f)| {
            (
                k.clone(),
                json!({"objects": f.objects, "exact": f.exact, "differs": f.differs,
                "not_written": f.not_written, "bytes_in": f.bytes_in, "bytes_out": f.bytes_out,
                "notes": f.notes}),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into();
    v["compression"] = s
        .methods
        .iter()
        .map(|(k, m)| {
            (
                k.clone(),
                json!({"streams": m.streams, "exact": m.exact, "not_encoded": m.not_encoded,
                "roundtrip_failed": m.roundtrip_failed, "stored_bytes": m.stored_bytes,
                "encoded_bytes": m.encoded_bytes,
                "size_delta": m.encoded_bytes as i64 - m.stored_bytes as i64,
                "exact_variants": m.variants, "passed_through": m.passed,
                "mismatches": m.mismatches}),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into();
    v["relayouts"] = json!(s.relayouts);
    v["passed_through"] = passed_through_json(s);
    let rewritten: u64 = s
        .formats
        .iter()
        .filter(|(k, _)| k.as_str() != "(unsupported)")
        .map(|(_, f)| f.bytes_in)
        .sum();
    let unsupported = s.formats.get("(unsupported)").map_or(0, |f| f.bytes_in);
    v["coverage"] = json!({
        "leaf_bytes_through_a_writer": rewritten,
        "leaf_bytes_without_a_writer": unsupported,
        "code_bytes_carried": s.carried_code_bytes,
        "opaque_bytes_carried": if level == Level::Two { s.carried_opaque_bytes } else { 0 },
        "compressed_stored_bytes_reencoded": s.methods.values().map(|m| m.stored_bytes).sum::<u64>()
            - s.passed_through.iter().filter_map(|p| p["bytes"].as_u64()).sum::<u64>(),
    });
    v["moved_regions"] = json!(s.moved.len());
    v["moved_sample"] = json!(s
        .moved
        .iter()
        .take(10)
        .map(|(l, a, b)| json!({"region": l, "from": a, "to": b}))
        .collect::<Vec<_>>());
    v
}

/// Level 2: the compressed streams carried as stored, counted by method and reason and
/// listed one by one.
fn passed_through_json(s: &PackStats) -> Value {
    let mut by: std::collections::BTreeMap<String, std::collections::BTreeMap<String, u64>> =
        Default::default();
    for p in &s.passed_through {
        let (m, r) = (
            p["method"].as_str().unwrap_or(""),
            p["reason"].as_str().unwrap_or(""),
        );
        *by.entry(m.to_string())
            .or_default()
            .entry(r.to_string())
            .or_default() += 1;
    }
    json!({
        "streams": s.passed_through.len(),
        "bytes": s.passed_through.iter().filter_map(|p| p["bytes"].as_u64()).sum::<u64>(),
        "by_method": by,
        "list": s.passed_through,
    })
}

fn owner(placements: &[(usize, usize, String)], off: usize) -> Value {
    match placements.iter().find(|(s, e, _)| *s <= off && off < *e) {
        Some((s, _, l)) => json!({"region": l, "region_offset": s, "offset_in_region": off - s}),
        None => json!({"region": "gap/fill"}),
    }
}

fn compare(
    original: &[u8],
    built: &[u8],
    stats: &PackStats,
    orig_place: &[(usize, usize, String)],
) -> Value {
    let identical = original == built;
    let mut v = json!({"sha256": sha256(built), "bytes": built.len(), "identical": identical});
    if !identical {
        let first = original
            .iter()
            .zip(built)
            .position(|(a, b)| a != b)
            .unwrap_or(original.len().min(built.len()));
        let differing = original.iter().zip(built).filter(|(a, b)| a != b).count()
            + original.len().abs_diff(built.len());
        v["first_mismatch"] = json!({"offset": first,
            "owner": owner(&stats.placements, first),
            "original_owner": owner(orig_place, first)});
        v["differing_bytes"] = json!(differing);
        v["size_delta"] = json!(built.len() as i64 - original.len() as i64);
    }
    v
}

/// Unpack `rom` into `dir`, pack it at both levels and compare each with the input. The
/// report's JSON is the log (also written to `log`); a failed step is the report's
/// failure, after the summary line.
pub fn rebuild(
    rom: &str,
    dir: &str,
    log: Option<&str>,
    jobs: usize,
    keep: bool,
) -> Result<crate::Report, String> {
    let t0 = Instant::now();
    let image = std::fs::read(rom).map_err(|e| format!("{rom}: {e}"))?;
    let h = ndskit::rom::Header::parse(&image).map_err(|e| format!("{rom}: {e}"))?;
    let d = Path::new(dir);
    std::fs::create_dir_all(d).map_err(|e| format!("{dir}: {e}"))?;
    let mut doc = json!({
        "schema": "ndskit.rom-rebuild-log/1",
        "release_key": ndskit::rom::release_key(&h, &image),
        "rom_sha256": sha256(&image),
        "rom_bytes": image.len(),
        "unit_code": h.unit_code,
    });
    let res = (|| -> Result<(), String> {
        doc["unpack"] = unpack_into(&image, d)?;
        let (l1, s1, t1) = pack_from(d, Level::One, jobs)?;
        let mut c1 = compare(&image, &l1, &s1, &s1.placements);
        c1["timing"] = t1;
        c1["stats"] = stats_json(&s1, Level::One);
        let orig_place = s1.placements.clone();
        doc["level1"] = c1;
        drop(l1);
        let (l2, s2, t2) = pack_from(d, Level::Two, jobs)?;
        let mut c2 = compare(&image, &l2, &s2, &orig_place);
        c2["timing"] = t2;
        c2["stats"] = stats_json(&s2, Level::Two);
        // Identical with every compressed stream re-encoded (none carried as stored).
        c2["passed_through_streams"] = json!(s2.passed_through.len());
        c2["identical_reencoded"] = json!(c2["identical"] == true && s2.passed_through.is_empty());
        c2["capacity_bytes"] = json!(h.capacity_bytes());
        c2["fits_capacity"] = json!(h.capacity_bytes().is_none_or(|c| l2.len() as u64 <= c));
        c2["parses"] = json!(ndskit::fs::FileSystem::parse(&l2).is_ok());
        if keep {
            std::fs::write(d.join("level2.nds"), &l2).map_err(|e| e.to_string())?;
        }
        doc["level2"] = c2;
        Ok(())
    })();
    if let Err(e) = &res {
        doc["error"] = json!(e);
    }
    doc["total_sec"] = json!(secs(t0));
    if !keep {
        let _ = std::fs::remove_dir_all(d.join("parts"));
        let _ = std::fs::remove_file(d.join("manifest.json"));
    }
    let text = serde_json::to_string_pretty(&doc).unwrap_or_default();
    if let Some(l) = log {
        std::fs::write(l, &text).map_err(|e| format!("{l}: {e}"))?;
    }
    let l1 = doc["level1"]["identical"].as_bool();
    let l2 = doc["level2"]["identical"].as_bool();
    let line = format!(
        "{}: level 1 {}, level 2 {} ({:.1}s)\n",
        doc["release_key"].as_str().unwrap_or(""),
        match l1 {
            Some(true) => "identical",
            Some(false) => "differs",
            None => "failed",
        },
        match l2 {
            Some(true) => "identical",
            Some(false) => "differs",
            None => "failed",
        },
        doc["total_sec"].as_f64().unwrap_or(0.0)
    );
    let line = match doc["level2"]["passed_through_streams"].as_u64() {
        Some(n) if n > 0 => line.replacen(
            " (",
            &format!(", {n} compressed streams carried as stored ("),
            1,
        ),
        _ => line,
    };
    let mut report = crate::Report::new(line, doc);
    report.failure = res.err();
    Ok(report)
}
