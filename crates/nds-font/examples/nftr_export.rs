//! Export one NFTR file: `nftr_export <font.nftr> <out-dir> [text]`.
//!
//! Writes `sheet.png` (glyph sheet), `metrics.json`, `font.bdf` and, when text is
//! given, `text.png` (text rendered with the font at 3x). For Shift_JIS fonts the text
//! may be given as `sjis:<hex bytes>`; otherwise it is a string in the font's encoding.
use nds_font::{
    bdf, glyph_sheet, metrics_json, render_codes, split_codes, str_to_codes, Font, RenderOptions,
    SheetOptions,
};

/// Deflate-compressed PNG: the stored encoder made 8-11 MB sheets for 7,000-glyph fonts.
fn png(image: &formatkit_core::Image) -> Vec<u8> {
    formatkit_codec::encode_rgba_png_with(
        image,
        512 << 20,
        &formatkit_codec::PngEncodeOptions::COMPRESSED,
    )
    .expect("encode png")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("usage: nftr_export <font.nftr> <out-dir> [text | sjis:<hex>]");
        std::process::exit(2);
    }
    let data = std::fs::read(&args[0]).expect("read font");
    let font = Font::parse(&data).expect("parse NFTR");
    let out = std::path::Path::new(&args[1]);
    std::fs::create_dir_all(out).expect("mkdir");
    let sheet = glyph_sheet(
        &font,
        &SheetOptions {
            columns: 32,
            scale: if font.glyphs().glyph_count() <= 512 {
                2
            } else {
                1
            },
            metrics: true,
        },
    )
    .expect("sheet");
    std::fs::write(out.join("sheet.png"), png(&sheet)).expect("write sheet");
    let json = serde_json::to_string_pretty(&metrics_json(&font)).expect("json");
    std::fs::write(out.join("metrics.json"), json).expect("write json");
    std::fs::write(out.join("font.bdf"), bdf(&font, "nftr")).expect("write bdf");
    if let Some(text) = args.get(2) {
        let text = text.replace("\\n", "\n");
        let codes = if let Some(hex) = text.strip_prefix("sjis:") {
            let bytes: Vec<u8> = hex
                .split_whitespace()
                .flat_map(|w| {
                    (0..w.len())
                        .step_by(2)
                        .map(move |i| u8::from_str_radix(&w[i..i + 2], 16).expect("hex"))
                })
                .collect();
            split_codes(font.encoding(), &bytes).expect("split")
        } else {
            str_to_codes(font.encoding(), &text).expect("encode text")
        };
        let opts = RenderOptions {
            h_space: 1,
            v_space: 2,
            scale: 3,
            ..RenderOptions::default()
        };
        let image = render_codes(&font, &codes, &opts).expect("render");
        std::fs::write(out.join("text.png"), png(&image)).expect("write render");
    }
    let g = font.glyphs();
    println!(
        "{}: version {:#06x}, {}, {} glyphs {}x{} {}bpp, flags {:#04x}, {} code points",
        args[0],
        font.version,
        font.encoding().name(),
        g.glyph_count(),
        g.cell_width,
        g.cell_height,
        g.bpp,
        g.flags,
        font.mapping().len()
    );
}
