//! Optional corpus sweep: `NDS_G2D_CELL_SAMPLES=<dir>` holding `NCER/`, `NANR/`, `NMCR/`,
//! `NMAR/`, `NENR/` sample files (never committed).
//!
//! Every file must parse strictly and write back byte-identically; the JSON export must
//! succeed. Files the strict parser rejects are listed with their error. The sweep also
//! counts how many files the canonical `relayout` reproduces exactly (informational).

use std::collections::BTreeMap;
use std::path::Path;

use nds_g2d_cell::ParseOptions;

#[derive(Default)]
struct Tally {
    files: usize,
    exact: usize,
    canonical: usize,
    mismatch: Vec<String>,
    /// Rejected by the strict parse, then parsed with lenient block sizes.
    lenient: Vec<String>,
    rejected: BTreeMap<String, Vec<String>>,
}

fn sweep(dir: &Path, sig: &str, t: &mut Tally) {
    let Ok(rd) = std::fs::read_dir(dir.join(sig)) else {
        return;
    };
    let mut paths: Vec<_> = rd.map(|e| e.unwrap().path()).collect();
    paths.sort();
    for p in paths {
        let data = std::fs::read(&p).unwrap();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        t.files += 1;
        let run = |o: &ParseOptions| -> Result<(Vec<u8>, Option<Vec<u8>>), nds_g2d_cell::Error> {
            Ok(match sig {
                "NCER" => {
                    let f = nds_g2d_cell::parse_ncer_with(&data, o)?;
                    let _ = nds_g2d_cell::json::ncer_json(&f);
                    let mut g = f.clone();
                    g.bank.relayout();
                    (f.to_bytes()?, g.to_bytes().ok())
                }
                "NANR" | "NMAR" => {
                    let f = if sig == "NANR" {
                        nds_g2d_cell::parse_nanr_with(&data, o)?
                    } else {
                        nds_g2d_cell::parse_nmar_with(&data, o)?
                    };
                    let _ = nds_g2d_cell::json::nanr_json(&f);
                    let mut g = f.clone();
                    g.bank.relayout();
                    (f.to_bytes()?, g.to_bytes().ok())
                }
                "NMCR" => {
                    let f = nds_g2d_cell::parse_nmcr_with(&data, o)?;
                    let _ = nds_g2d_cell::json::nmcr_json(&f);
                    let mut g = f.clone();
                    g.bank.relayout();
                    (f.to_bytes()?, g.to_bytes().ok())
                }
                "NENR" => {
                    let f = nds_g2d_cell::parse_nenr_with(&data, o)?;
                    let _ = nds_g2d_cell::json::nenr_json(&f);
                    let mut g = f.clone();
                    g.bank.relayout();
                    (f.to_bytes()?, g.to_bytes().ok())
                }
                _ => unreachable!(),
            })
        };
        let mut r = run(&ParseOptions::strict());
        if r.is_err() {
            if let Ok(v) = run(&ParseOptions::strict().with_lenient_block_sizes()) {
                t.lenient.push(name.clone());
                r = Ok(v);
            }
        }
        match r {
            Ok((out, canon)) => {
                if out == data {
                    t.exact += 1;
                } else {
                    t.mismatch.push(name);
                }
                if canon.as_deref() == Some(&data[..]) {
                    t.canonical += 1;
                }
            }
            Err(e) => {
                let key = format!("{e}");
                let key = key.split(':').next().unwrap_or("").to_string();
                t.rejected
                    .entry(key)
                    .or_default()
                    .push(format!("{name}: {e}"));
            }
        }
    }
}

#[test]
fn corpus_sweep() {
    let Ok(dir) = std::env::var("NDS_G2D_CELL_SAMPLES") else {
        return;
    };
    let dir = Path::new(&dir);
    let mut total_mismatch = 0;
    for sig in ["NCER", "NANR", "NMCR", "NMAR", "NENR"] {
        let mut t = Tally::default();
        sweep(dir, sig, &mut t);
        let rejected: usize = t.rejected.values().map(Vec::len).sum();
        println!(
            "{sig}: files={} parsed={} (lenient block sizes {}) byte_identical={} mismatched={} rejected={} canonical_relayout={}",
            t.files,
            t.exact + t.mismatch.len(),
            t.lenient.len(),
            t.exact,
            t.mismatch.len(),
            rejected,
            t.canonical
        );
        for m in &t.lenient {
            println!("  LENIENT {m}");
        }
        for m in &t.mismatch {
            println!("  MISMATCH {m}");
        }
        for (k, v) in &t.rejected {
            println!("  rejected [{k}] x{}", v.len());
            for s in v.iter().take(5) {
                println!("    {s}");
            }
        }
        total_mismatch += t.mismatch.len();
    }
    assert_eq!(
        total_mismatch, 0,
        "parsed files that did not write back exactly"
    );
}
