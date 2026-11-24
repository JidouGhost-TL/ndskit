//! `textjson <file> <out.json>`: JSON export of any text container nds-text parses
//! (message resource, STRL, GNAL, else a detected offset table).
use nds_text::TextEncoding;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [inp, out] = a.as_slice() else {
        eprintln!("usage: textjson <file> <out.json>");
        std::process::exit(2);
    };
    let d = std::fs::read(inp).expect("read");
    let v = if nds_text::bmg::is_bmg(&d) {
        nds_text::export::bmg_to_json(&nds_text::Bmg::parse(&d).expect("bmg")).expect("json")
    } else if nds_text::strl::is_strl(&d) {
        nds_text::strl::Strl::parse(&d).expect("strl").to_json()
    } else if nds_text::gnal::is_gnal(&d) {
        nds_text::gnal::Gnal::parse(&d).expect("gnal").to_json()
    } else {
        let encs = [
            TextEncoding::Utf8,
            TextEncoding::ShiftJis,
            TextEncoding::Utf16Le,
            TextEncoding::Cp1252,
        ];
        let t =
            nds_text::offtab::OffsetTable::detect(&d, &encs, 3).expect("no text container found");
        serde_json::json!({
            "format": "offset-table",
            "layout": format!("{:?}", t.layout),
            "strings": t.strings().iter().map(|m| m.to_escaped()).collect::<Vec<_>>(),
        })
    };
    std::fs::write(out, serde_json::to_string_pretty(&v).unwrap()).expect("write");
}
