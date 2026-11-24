//! Optional sweep over real data: `NDSKIT_SDAT_SAMPLES=<dir>[:<dir>...]` (never
//! committed) holding `.sdat` archives and loose `.sseq` / `.ssar` / `.sbnk` files.
//! Every SDAT must re-serialize byte-identically, and so must every SSEQ, SSAR and
//! SBNK (inside an archive or loose); every sequence must also export to MIDI, and
//! every name in an archive's symbol block must resolve to its record.

use nds_snd::sdat::{FileLayout, Section};
use nds_snd::{midi, Sbnk, Sdat, SeqData, SeqItem, Ssar, Sseq};
use std::collections::{BTreeMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Default)]
struct Tally {
    ok: usize,
    unique: HashSet<u64>,
    failures: Vec<String>,
}

#[derive(Default)]
struct Stats {
    t: BTreeMap<&'static str, Tally>,
    other: BTreeMap<String, usize>,
    layouts: BTreeMap<String, usize>,
    midi_files: usize,
    seq_raw_regions: usize,
    seq_unreachable: usize,
    seq_raw_nonzero: usize,
    sbnk_reordered: usize,
    sbnk_shared: usize,
    sbnk_orphans: usize,
}

fn hash(b: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    b.hash(&mut h);
    h.finish()
}

fn first_diff(a: &[u8], b: &[u8]) -> usize {
    a.iter()
        .zip(b)
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()))
}

impl Stats {
    fn record(
        &mut self,
        key: &'static str,
        label: &str,
        input: &[u8],
        res: Result<Vec<u8>, String>,
    ) {
        let tally = self.t.entry(key).or_default();
        match res {
            Ok(out) if out == input => {
                tally.ok += 1;
                tally.unique.insert(hash(input));
            }
            Ok(out) => tally.failures.push(format!(
                "{label}: write differs at {:#x} (len {} vs {})",
                first_diff(&out, input),
                out.len(),
                input.len()
            )),
            Err(e) => tally.failures.push(format!("{label}: {e}")),
        }
    }

    fn seq_stats(&mut self, d: &SeqData) {
        for i in &d.items {
            if let SeqItem::Unreachable { .. } = i {
                self.seq_unreachable += 1;
            }
            if let SeqItem::Raw { bytes, .. } = i {
                self.seq_raw_regions += 1;
                // Unreachable `fin`s (after a jump) and zero padding are expected.
                let fins = bytes.iter().take_while(|&&b| b == 0xff).count();
                if bytes[fins..].iter().any(|&b| b != 0) {
                    self.seq_raw_nonzero += 1;
                }
            }
        }
    }

    /// Round-trip one member; returns false for signatures this crate does not own.
    fn member(&mut self, label: &str, d: &[u8]) -> bool {
        match d.get(..4) {
            Some(b"SSEQ") => {
                let res = Sseq::parse(d).map_err(|e| e.to_string()).and_then(|s| {
                    self.seq_stats(&s.data);
                    midi::sseq_to_smf(&s).map_err(|e| format!("midi: {e}"))?;
                    self.midi_files += 1;
                    s.to_bytes().map_err(|e| e.to_string())
                });
                self.record("SSEQ", label, d, res);
            }
            Some(b"SSAR") => {
                let res = Ssar::parse(d).map_err(|e| e.to_string()).and_then(|s| {
                    self.seq_stats(&s.data);
                    for i in 0..s.entries.len() {
                        if s.entries[i].offset.is_some() {
                            midi::ssar_to_smf(&s, i).map_err(|e| format!("midi {i}: {e}"))?;
                            self.midi_files += 1;
                        }
                    }
                    s.to_bytes().map_err(|e| e.to_string())
                });
                self.record("SSAR", label, d, res);
            }
            Some(b"SBNK") => {
                let res = Sbnk::parse(d).map_err(|e| e.to_string()).and_then(|s| {
                    if s.placement != s.canonical_placement() {
                        let slots: HashSet<_> = s.placement.iter().flatten().collect();
                        if slots.len() < s.placement.iter().flatten().count() {
                            self.sbnk_shared += 1;
                        } else {
                            self.sbnk_reordered += 1;
                        }
                    }
                    if s.gaps.iter().any(|g| !g.is_empty()) {
                        self.sbnk_orphans += 1;
                    }
                    let _ = s.to_json(None);
                    s.to_bytes().map_err(|e| e.to_string())
                });
                self.record("SBNK", label, d, res);
            }
            _ => return false,
        }
        true
    }

    fn sdat(&mut self, name: &str, bytes: &[u8]) {
        let sdat = match Sdat::parse(bytes) {
            Ok(s) => s,
            Err(e) => {
                self.t
                    .entry("SDAT")
                    .or_default()
                    .failures
                    .push(format!("{name}: parse: {e}"));
                return;
            }
        };
        let layout = match &sdat.file_layout {
            FileLayout::Aligned(a) => format!("aligned {a}"),
            FileLayout::Explicit { .. } => "explicit".into(),
        };
        *self.layouts.entry(layout).or_default() += 1;
        self.record(
            "SDAT",
            name,
            bytes,
            sdat.to_bytes().map_err(|e| e.to_string()),
        );
        for (id, f) in sdat.files.iter().enumerate() {
            if !self.member(&format!("{name} file {id}"), &f.data) {
                let sig = f
                    .data
                    .get(..4)
                    .map(|s| String::from_utf8_lossy(s).into_owned())
                    .unwrap_or_default();
                *self.other.entry(sig).or_default() += 1;
            }
        }
        for e in sdat.entries() {
            if let (Some(n), Some(_)) = (&e.name, e.file_id) {
                let found = sdat
                    .lookup(e.section, n)
                    .and_then(|i| sdat.file_of(e.section, i));
                assert_eq!(
                    found,
                    sdat.file_of(e.section, e.index),
                    "{name}: lookup {n}"
                );
            }
        }
        let _ = sdat.to_json();
        let _ = Section::ALL;
    }
}

#[test]
fn corpus_sweep() {
    let Ok(dirs) = std::env::var("NDSKIT_SDAT_SAMPLES") else {
        return;
    };
    let mut paths: Vec<_> = dirs
        .split(':')
        .flat_map(|d| std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()))
        .filter(|p| {
            matches!(
                p.extension().and_then(|e| e.to_str()),
                Some("sdat" | "sseq" | "ssar" | "sbnk")
            )
        })
        .collect();
    paths.sort();
    assert!(
        !paths.is_empty(),
        "NDSKIT_SDAT_SAMPLES set but no sound files found"
    );
    let mut st = Stats::default();
    let mut loose = 0;
    for path in &paths {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(path).unwrap();
        if path.extension().and_then(|e| e.to_str()) == Some("sdat") {
            st.sdat(&name, &bytes);
        } else {
            loose += 1;
            if !st.member(&name, &bytes) {
                st.t.entry("loose")
                    .or_default()
                    .failures
                    .push(format!("{name}: unexpected signature"));
            }
        }
    }
    let mut failed = 0;
    eprintln!("{} paths ({loose} loose members)", paths.len());
    for (k, v) in &st.t {
        eprintln!(
            "{k}: {} round-tripped byte-identically ({} unique), {} failed",
            v.ok,
            v.unique.len(),
            v.failures.len()
        );
        for f in v.failures.iter().take(20) {
            eprintln!("  {f}");
        }
        failed += v.failures.len();
    }
    eprintln!("SDAT FILE layouts: {:?}", st.layouts);
    eprintln!("other members (opaque here): {:?}", st.other);
    eprintln!(
        "MIDI files exported: {}; unreachable commands: {}; raw regions: {} ({} other than fin + zero padding)",
        st.midi_files, st.seq_unreachable, st.seq_raw_regions, st.seq_raw_nonzero
    );
    eprintln!(
        "SBNK: {} with reordered records, {} with shared records, {} with orphaned records",
        st.sbnk_reordered, st.sbnk_shared, st.sbnk_orphans
    );
    assert_eq!(failed, 0, "corpus failures");
}
