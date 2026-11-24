//! `gifpng <in.gif> <out.png>`: first composed frame.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let g = nds_engine_gfx::gif::Gif::parse(&std::fs::read(&a[1]).unwrap()).unwrap();
    let f = g.frames().unwrap();
    let png = formatkit_codec::png::encode_rgba_png_with(
        &f[0].image,
        1 << 28,
        &formatkit_codec::png::PngEncodeOptions::COMPRESSED,
    )
    .unwrap();
    std::fs::write(&a[2], png).unwrap();
}
