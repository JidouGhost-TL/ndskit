//! `detect <file> [font.nftr ...]`: encoding detection for one file; prints each
//! candidate's coverage and the first kept runs of the best one.
use nds_text::detect::{detect, runs, Candidate, GlyphTable};
use nds_text::TextEncoding;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(path) = args.first() else {
        eprintln!("usage: detect <file> [font.nftr ...]");
        std::process::exit(2);
    };
    let data = std::fs::read(path).expect("read");
    let tables: Vec<(String, GlyphTable)> = args[1..]
        .iter()
        .map(|f| {
            let font = nds_font::Font::parse(&std::fs::read(f).expect("read font")).expect("NFTR");
            (format!("glyphs:{f}"), GlyphTable::from_font(&font))
        })
        .collect();
    let d = detect(&data, &tables, 0.3);
    for s in &d.scores {
        println!(
            "{:>40} {:.3} runs={} chars={} ascii={}",
            s.name, s.coverage, s.runs, s.chars, s.ascii_only
        );
    }
    println!("best: {:?} ({:.3})", d.best, d.best_coverage);
    let Some(best) = d
        .scores
        .iter()
        .max_by(|a, b| a.coverage.total_cmp(&b.coverage))
    else {
        return;
    };
    let cand = match TextEncoding::from_name(&best.name) {
        Some(e) => Candidate::Encoding(e),
        None => Candidate::Glyphs(&tables.iter().find(|t| t.0 == best.name).unwrap().1),
    };
    for r in runs(cand, &data, 0).iter().take(12) {
        let text = match cand {
            Candidate::Encoding(e) => nds_text::Codec::new(e, nds_text::TagStyle::None)
                .decode_all(&data[r.start..r.end])
                .to_escaped(),
            Candidate::Glyphs(g) => g.decode_lossy(&data[r.start..r.end]),
        };
        println!(
            "  @{:#07x} {:?}",
            r.start,
            text.chars().take(80).collect::<String>()
        );
    }
}
