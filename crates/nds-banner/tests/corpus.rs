//! Optional sweeps over real data (never committed):
//!
//! * `NDSKIT_BANNER_SAMPLES=<dir of .bnr>` — banner files cut to their stored size;
//! * `NDSKIT_SAMPLES=<dir of .nds>` — cartridge images, banner located via the header.
//!
//! Every banner must parse, re-serialize byte-identically, carry verifying checksums,
//! and export (PNG + JSON). Counts per kind and every failure are printed; any failure
//! fails the test.

use std::collections::BTreeMap;
use std::path::PathBuf;

use nds_banner::{Banner, Kind};

fn files(var: &str, ext: &str) -> Option<Vec<PathBuf>> {
    let dir = std::env::var(var).ok()?;
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some(ext))
        .collect();
    v.sort();
    assert!(!v.is_empty(), "{var} set but no .{ext} files found");
    Some(v)
}

fn check(name: &str, data: &[u8], kinds: &mut BTreeMap<String, usize>) -> Result<(), String> {
    let b = Banner::parse(data).map_err(|e| format!("{name}: parse: {e}"))?;
    let out = b.to_bytes().map_err(|e| format!("{name}: write: {e}"))?;
    if out[..] != data[..b.kind.size()] {
        return Err(format!("{name}: round-trip differs"));
    }
    b.verify().map_err(|e| format!("{name}: {e}"))?;
    b.icon_png().map_err(|e| format!("{name}: png: {e}"))?;
    let j = b.to_json();
    if j["titles"].as_object().map(|o| o.len()) != Some(b.kind.titles()) {
        return Err(format!("{name}: json titles"));
    }
    if let Some(a) = &b.animation {
        for k in a.keys() {
            a.render_key(*k);
        }
    }
    *kinds.entry(format!("{:?}", b.kind)).or_default() += 1;
    Ok(())
}

fn report(label: &str, total: usize, kinds: &BTreeMap<String, usize>, failures: &[String]) {
    eprintln!(
        "{label}: {total} banners, {} round-tripped with verified CRCs, {} failures; kinds {kinds:?}",
        total - failures.len(),
        failures.len()
    );
    for f in failures {
        eprintln!("  FAIL {f}");
    }
    assert!(failures.is_empty(), "{} banner failures", failures.len());
}

#[test]
fn banner_file_sweep() {
    let Some(paths) = files("NDSKIT_BANNER_SAMPLES", "bnr") else {
        return;
    };
    let mut kinds = BTreeMap::new();
    let mut failures = Vec::new();
    for p in &paths {
        let data = std::fs::read(p).unwrap();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if let Err(e) = check(&name, &data, &mut kinds) {
            failures.push(e);
        } else if Kind::sniff(&data).map(Kind::size) != Some(data.len()) {
            failures.push(format!("{name}: sample is not exactly its kind's size"));
        }
    }
    report("banner files", paths.len(), &kinds, &failures);
}

#[test]
fn rom_banner_sweep() {
    let Some(paths) = files("NDSKIT_SAMPLES", "nds") else {
        return;
    };
    let mut kinds = BTreeMap::new();
    let mut failures = Vec::new();
    for p in &paths {
        let image = std::fs::read(p).unwrap();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let h = nds_rom::Header::parse(&image).unwrap();
        if h.banner_offset == 0 {
            continue;
        }
        let data = &image[h.banner_offset as usize..];
        if let Err(e) = check(&name, data, &mut kinds) {
            failures.push(e);
        }
    }
    report("cartridge images", paths.len(), &kinds, &failures);
}
