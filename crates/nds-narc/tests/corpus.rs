//! Optional sweep over real archives (never committed):
//! `NDSKIT_NARC_SAMPLES=<dir of .narc>` (decompressed archives, e.g. from the
//! `harvest` example).
//!
//! For every archive: strict parse; byte-identical re-serialization; every file
//! readable with a safe extract path; the canonical layout detected and an unmodified
//! [`Repacker`] build byte-identical whenever it is; and a repack that grows file 0
//! keeps every other file and every name. Counts and failures are printed; any
//! failure fails the test.

use std::collections::BTreeMap;

use nds_narc::{NameTableLayout, Narc, Repacker};

#[test]
fn narc_sweep() {
    let Ok(dir) = std::env::var("NDSKIT_NARC_SAMPLES") else {
        return;
    };
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("narc"))
        .collect();
    paths.sort();
    assert!(
        !paths.is_empty(),
        "NDSKIT_NARC_SAMPLES set but no .narc files"
    );

    let mut stats: BTreeMap<String, usize> = BTreeMap::new();
    let mut bump = |k: String| *stats.entry(k).or_default() += 1;
    let mut failures = Vec::new();
    let (mut files, mut parsed, mut identical, mut canonical, mut repacked) = (0, 0, 0, 0, 0);

    for p in &paths {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let data = std::fs::read(p).unwrap();
        let narc = match Narc::parse(&data) {
            Ok(n) => n,
            Err(e) => {
                failures.push(format!("{name}: parse: {e}"));
                continue;
            }
        };
        parsed += 1;
        files += narc.len();
        match narc.to_bytes() {
            Ok(b) if b == data => identical += 1,
            Ok(_) => {
                failures.push(format!("{name}: re-serialization differs"));
                continue;
            }
            Err(e) => {
                failures.push(format!("{name}: write: {e}"));
                continue;
            }
        }
        for m in narc.members() {
            if let Err(e) = narc.extract_path(m.id) {
                failures.push(format!("{name}: file {}: {e}", m.id));
            }
        }
        bump(format!("byte order {:#06x}", narc.byte_order));
        bump(if narc.has_names() {
            "named".into()
        } else {
            "unnamed".into()
        });
        if let NameTableLayout::Raw(_) = narc.fnt_layout {
            bump("non-canonical name table".into());
        }
        if !narc.trailing.is_empty() {
            bump("bytes after fileSize".into());
        }
        if !narc.slack.is_empty() {
            bump("slack inside fileSize".into());
        }
        match narc.detect_layout() {
            Some(layout) => {
                canonical += 1;
                bump(format!(
                    "layout align {} pad {:#04x} tail {:?}",
                    layout.alignment, layout.padding, layout.tail
                ));
                match Repacker::new(&narc).build().and_then(|n| n.to_bytes()) {
                    Ok(b) if b == data => repacked += 1,
                    Ok(_) => failures.push(format!("{name}: unmodified repack differs")),
                    Err(e) => failures.push(format!("{name}: repack: {e}")),
                }
            }
            None => bump("layout not canonical".into()),
        }
        if !narc.is_empty() {
            let mut grown = narc.file(0).unwrap().to_vec();
            grown.extend_from_slice(&[0x5A; 5]);
            let mut r = Repacker::new(&narc);
            r.replace(0, grown.clone()).unwrap();
            match r.build() {
                Ok(m) => {
                    let ok = m.file(0) == Some(&grown[..])
                        && (1..narc.len() as u16).all(|id| m.file(id) == narc.file(id))
                        && (0..narc.len() as u16).all(|id| m.path(id) == narc.path(id));
                    if !ok {
                        failures.push(format!("{name}: grown repack changed other files"));
                    }
                }
                Err(e) => failures.push(format!("{name}: grown repack: {e}")),
            }
        }
    }

    eprintln!(
        "NARC sweep: {} archives ({files} files): {parsed} parsed, {identical} \
         byte-identical, {canonical} in canonical layout, {repacked} identical after \
         unmodified repack; {} failures",
        paths.len(),
        failures.len()
    );
    for (k, v) in &stats {
        eprintln!("  {v:>6}  {k}");
    }
    for f in failures.iter().take(50) {
        eprintln!("  FAIL {f}");
    }
    assert!(failures.is_empty(), "{} NARC failures", failures.len());
}
