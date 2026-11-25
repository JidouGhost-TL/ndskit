//! `framed_survey <harvest root>`: parse every file of every group strictly, write it back and
//! print the tallies (`corpus::survey`).

fn main() {
    let root = std::env::args()
        .nth(1)
        .expect("usage: framed_survey <harvest root>");
    for (g, t) in nds_g2d_legacy::corpus::survey(std::path::Path::new(&root)) {
        println!(
            "== {g}: files {} exact {} rejected {} mismatched {}",
            t.files,
            t.exact,
            t.rejected.len(),
            t.mismatched.len()
        );
        for (k, v) in &t.variants {
            println!("   {k}: {v}");
        }
        for (p, e) in t.rejected.iter().take(5) {
            println!("   REJECT {e}  {}", p.display());
        }
        for p in t.mismatched.iter().take(5) {
            println!("   MISMATCH {}", p.display());
        }
    }
}
