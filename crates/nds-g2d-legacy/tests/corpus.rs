//! Corpus round trip: `NDS_G2D_LEGACY_CORPUS=<harvest root>` (layout
//! `<group>/<release key>/<file>`). Every file is parsed strictly and written back;
//! any byte difference fails the test. `NDS_G2D_LEGACY_MAX_REJECTS` bounds the strict
//! rejections (default: unlimited, they are printed).
use std::path::PathBuf;

#[test]
fn corpus_round_trip() {
    let Some(root) = std::env::var_os("NDS_G2D_LEGACY_CORPUS").map(PathBuf::from) else {
        eprintln!("NDS_G2D_LEGACY_CORPUS not set; skipping");
        return;
    };
    let max_rejects: usize = std::env::var("NDS_G2D_LEGACY_MAX_REJECTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(usize::MAX);
    let tallies = nds_g2d_legacy::corpus::survey(&root);
    let (mut total, mut exact, mut rejected, mut mismatched) = (0, 0, 0, 0);
    for (g, t) in &tallies {
        println!(
            "{g:10} files {:6} titles {:4} exact {:6} rejected {:5} mismatched {}",
            t.files,
            t.titles.len(),
            t.exact,
            t.rejected.len(),
            t.mismatched.len()
        );
        for (k, v) in &t.variants {
            println!("    {v:6} {k}");
        }
        let mut reasons = std::collections::BTreeMap::<String, usize>::new();
        for (_, why) in &t.rejected {
            *reasons.entry(why.clone()).or_default() += 1;
        }
        for (why, n) in &reasons {
            println!("    rejected {n:5}: {why}");
        }
        for p in &t.mismatched {
            println!("    MISMATCH {}", p.display());
        }
        if !g.starts_with("set:") && !g.starts_with("foreign:") {
            total += t.files;
            exact += t.exact;
            rejected += t.rejected.len();
            mismatched += t.mismatched.len();
        }
    }
    println!("TOTAL files {total} exact {exact} rejected {rejected} mismatched {mismatched}");
    assert_eq!(mismatched, 0, "byte mismatches");
    assert!(
        rejected <= max_rejects,
        "{rejected} rejections > {max_rejects}"
    );
}
