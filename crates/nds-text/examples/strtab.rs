//! String-table finder.
//!
//! ```text
//! strtab <file> [--base 0x2000000] [--enc shift_jis] [--min 4] [--json out.json]
//! ```
//! Without `--base` entries are tried as file offsets and table-relative offsets (32- and
//! 16-bit); with `--base` (a code image's RAM address, e.g. from `ndskit unpack-code`)
//! 32-bit absolute pointers are tried as well.
use nds_text::strtab::{find_tables, Addressing, Options};
use nds_text::TextEncoding;
use serde_json::json;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let Some(path) = a.first() else {
        eprintln!("usage: strtab <file> [--base ADDR] [--enc NAME] [--min N] [--json OUT]");
        std::process::exit(2);
    };
    let data = std::fs::read(path).expect("read");
    let mut opts = Options::default();
    let mut json_out = None;
    let mut i = 1;
    while i < a.len() {
        let v = a.get(i + 1).cloned().unwrap_or_default();
        match a[i].as_str() {
            "--base" => {
                let b = u32::from_str_radix(v.trim_start_matches("0x"), 16).expect("hex base");
                opts.addressing.push(Addressing::Absolute(b));
            }
            "--enc" => opts.encodings = vec![TextEncoding::from_name(&v).expect("encoding")],
            "--min" => opts.min_entries = v.parse().expect("min"),
            "--json" => json_out = Some(v),
            o => panic!("unknown option {o}"),
        }
        i += 2;
    }
    let tables = find_tables(&data, &opts);
    let mut out = Vec::new();
    for t in &tables {
        println!(
            "@{:#08x} {} x u{} {:?} {} ({} chars)",
            t.offset,
            t.entries.len(),
            t.width * 8,
            t.addressing,
            t.encoding.name(),
            t.chars()
        );
        for e in t.entries.iter().take(4) {
            println!(
                "    -> {:#08x} {:?}",
                e.target,
                e.text.to_escaped().chars().take(60).collect::<String>()
            );
        }
        out.push(json!({
            "offset": t.offset, "width": t.width, "addressing": format!("{:?}", t.addressing),
            "encoding": t.encoding.name(),
            "entries": t.entries.iter().map(|e| json!({"value": e.value, "target": e.target,
                "text": e.text.to_escaped()})).collect::<Vec<_>>(),
        }));
    }
    eprintln!("{} tables", tables.len());
    if let Some(o) = json_out {
        std::fs::write(o, serde_json::to_string_pretty(&out).unwrap()).expect("write json");
    }
}
