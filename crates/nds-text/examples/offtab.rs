//! Offset-table string files.
//!
//! ```text
//! offtab show <file> [--json out.json]   detect the layout, print it and the strings
//! offtab scan <dir>                      detect over every file below <dir>; one JSON
//!                                        line per file (layout or null, round trip ok)
//! ```
use nds_text::offtab::OffsetTable;
use nds_text::TextEncoding;
use serde_json::json;

const ENCS: [TextEncoding; 4] = [
    TextEncoding::Utf8,
    TextEncoding::ShiftJis,
    TextEncoding::Utf16Le,
    TextEncoding::Cp1252,
];

fn describe(t: &OffsetTable) -> serde_json::Value {
    json!({
        "table": t.layout.table, "width": t.layout.width,
        "base": format!("{:?}", t.layout.base),
        "fields": t.layout.fields.iter().map(|f| format!("{f:?}")).collect::<Vec<_>>(),
        "encoding": t.layout.encoding.name(), "entries": t.offsets.len(),
        "magic": String::from_utf8_lossy(&t.header[..t.header.len().min(4)]),
    })
}

fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("show") => {
            let data = std::fs::read(&a[1]).expect("read");
            let Some(t) = OffsetTable::detect(&data, &ENCS, 2) else {
                println!("no offset table found");
                return;
            };
            assert_eq!(t.to_bytes(), data, "round trip");
            let strings: Vec<String> = t.strings().iter().map(|m| m.to_escaped()).collect();
            let mut v = describe(&t);
            println!("{v}");
            for (i, s) in strings.iter().enumerate().take(20) {
                println!("  [{i}] {s:?}");
            }
            v["strings"] = json!(strings);
            if a.get(2).map(String::as_str) == Some("--json") {
                std::fs::write(&a[3], serde_json::to_string_pretty(&v).unwrap()).expect("write");
            }
        }
        Some("scan") => {
            let mut files = Vec::new();
            walk(std::path::Path::new(&a[1]), &mut files);
            files.sort();
            for p in files {
                let Ok(data) = std::fs::read(&p) else {
                    continue;
                };
                let row = match OffsetTable::detect(&data, &ENCS, 3) {
                    Some(t) => {
                        let mut v = describe(&t);
                        v["roundtrip"] = json!(t.to_bytes() == data);
                        // Edit check: rewrite every string unchanged through set_strings.
                        let mut e = t.clone();
                        let ok = e.set_strings(&t.strings()).is_ok()
                            && OffsetTable::parse(&e.to_bytes(), &t.layout)
                                .map(|r| r.strings() == t.strings())
                                .unwrap_or(false);
                        v["relayout_ok"] = json!(ok);
                        v["relayout_identical"] = json!(e.to_bytes() == data);
                        v
                    }
                    None => serde_json::Value::Null,
                };
                println!(
                    "{}",
                    json!({"file": p.display().to_string(), "layout": row})
                );
            }
        }
        _ => {
            eprintln!("usage: offtab show <file> [--json out] | offtab scan <dir>");
            std::process::exit(2);
        }
    }
}
