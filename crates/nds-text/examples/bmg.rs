//! Message resource tool.
//!
//! ```text
//! bmg json   <in.bmg> <out.json>                 JSON export
//! bmg po     <in.bmg> <out.po>                   PO template
//! bmg import <in.bmg> <edited.json|.po> <out.bmg> apply edits, write the resource
//! bmg render <in.bmg> <font.nftr> <index> <out.png>  render one message with a font
//! ```
use nds_text::message::Segment;
use nds_text::{export, Bmg, TextEncoding};

fn load(p: &str) -> Bmg {
    Bmg::parse(&std::fs::read(p).expect("read bmg")).expect("parse bmg")
}

/// Character codes of a message's text in the font's encoding; tags are dropped.
pub fn font_codes(font: &nds_font::Font, m: &nds_text::Message) -> Vec<u16> {
    let enc = match font.encoding() {
        nds_font::Encoding::Utf8 => TextEncoding::Utf8,
        nds_font::Encoding::Utf16 => TextEncoding::Utf16Le,
        nds_font::Encoding::ShiftJis => TextEncoding::ShiftJis,
        nds_font::Encoding::Cp1252 => TextEncoding::Cp1252,
    };
    let mut bytes = Vec::new();
    for s in &m.segments {
        if let Segment::Text(t) = s {
            for c in t.chars() {
                if !nds_text::encoding::encode_char(enc, c, &mut bytes) {
                    nds_text::encoding::encode_char(enc, '?', &mut bytes);
                }
            }
        }
    }
    nds_font::split_codes(font.encoding(), &bytes).expect("split codes")
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["json", i, o] => {
            let j = export::bmg_to_json(&load(i)).expect("export");
            std::fs::write(o, serde_json::to_string_pretty(&j).unwrap()).expect("write");
        }
        ["po", i, o] => {
            let name = std::path::Path::new(i)
                .file_name()
                .unwrap()
                .to_string_lossy();
            std::fs::write(o, export::bmg_to_po(&load(i), &name).expect("po")).expect("write");
        }
        ["import", i, e, o] => {
            let mut b = load(i);
            let text = std::fs::read_to_string(e).expect("read edits");
            if e.ends_with(".po") {
                export::apply_po(&mut b, &text).expect("apply po");
            } else {
                let v: serde_json::Value = serde_json::from_str(&text).expect("json");
                export::apply_json(&mut b, &v).expect("apply json");
            }
            std::fs::write(o, b.to_bytes().expect("write")).expect("write");
        }
        ["render", i, f, idx, o] => {
            let b = load(i);
            let font = nds_font::Font::parse(&std::fs::read(f).expect("read font")).expect("nftr");
            let m = &b.messages().expect("messages")[idx.parse::<usize>().expect("index")];
            let codes = font_codes(&font, m);
            let opts = nds_font::RenderOptions {
                scale: 2,
                ..Default::default()
            };
            let img = nds_font::render_codes(&font, &codes, &opts).expect("render");
            let png = formatkit_image::encode_png_rgba(
                &img,
                formatkit_image::PngEncodeOptions::STORED,
                64 << 20,
            )
            .expect("png");
            std::fs::write(o, png).expect("write png");
            println!("{}", m.to_escaped());
        }
        _ => {
            eprintln!("usage: bmg json|po <in> <out> | import <in> <edits> <out> | render <in> <font> <index> <out.png>");
            std::process::exit(2);
        }
    }
}
