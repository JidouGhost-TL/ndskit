//! `render <text-file> <font.nftr> <out.png> [--enc NAME] [--lines N]`: decode a text
//! file (encoding detected unless given; a BOM is dropped), take the first N lines
//! (default 8) and render them with the font (`nds_font::render_text`, falling back to
//! `render_codes` through the font's own encoding). Prints the decoded lines.
use nds_text::{detect, Codec, TagStyle, TextEncoding};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        eprintln!("usage: render <text-file> <font.nftr> <out.png> [--enc NAME] [--lines N]");
        std::process::exit(2);
    }
    let data = std::fs::read(&a[0]).expect("read text");
    let font = nds_font::Font::parse(&std::fs::read(&a[1]).expect("read font")).expect("nftr");
    let mut enc = None;
    let mut lines = 8usize;
    let mut i = 3;
    while i + 1 < a.len() {
        match a[i].as_str() {
            "--enc" => enc = Some(TextEncoding::from_name(&a[i + 1]).expect("encoding")),
            "--lines" => lines = a[i + 1].parse().expect("lines"),
            o => panic!("unknown option {o}"),
        }
        i += 2;
    }
    let enc = enc.unwrap_or_else(|| {
        let d = detect::detect(&data, &[], 0.1);
        match d.best.as_deref() {
            Some("ascii") | None => TextEncoding::Utf8,
            Some(n) => TextEncoding::from_name(n).expect("detected encoding"),
        }
    });
    let text = Codec::new(enc, TagStyle::None).decode_all(&data).plain();
    let text = text.trim_start_matches('\u{feff}').replace('\r', "");
    let body: Vec<&str> = text.lines().take(lines).collect();
    let body = body.join("\n");
    println!(
        "encoding {} / font {}:\n{body}",
        enc.name(),
        font.encoding().name()
    );
    let opts = nds_font::RenderOptions {
        scale: 2,
        ..Default::default()
    };
    let img = match nds_font::render_text(&font, &body, &opts) {
        Ok(i) => i,
        Err(_) => {
            // Shift_JIS fonts: go through the font's byte encoding.
            let mut bytes = Vec::new();
            for c in body.chars() {
                if !nds_text::encoding::encode_char(TextEncoding::ShiftJis, c, &mut bytes) {
                    bytes.push(b'?');
                }
            }
            let codes = nds_font::split_codes(font.encoding(), &bytes).expect("codes");
            nds_font::render_codes(&font, &codes, &opts).expect("render")
        }
    };
    let png = formatkit_image::encode_png_rgba(
        &img,
        formatkit_image::PngEncodeOptions::STORED,
        64 << 20,
    )
    .expect("png");
    std::fs::write(&a[2], png).expect("write png");
}
