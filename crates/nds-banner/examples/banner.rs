//! Export a banner: `banner <banner.bnr | image.nds> OUT_DIR`.
//!
//! Writes `banner.json` (titles, checksums, animation keys), `icon.png`, and one PNG
//! per animation image/palette pair of a TWL banner.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        eprintln!("usage: banner <banner.bnr | image.nds> OUT_DIR");
        std::process::exit(2);
    }
    let data = std::fs::read(&args[0]).expect("read input");
    let banner = if nds_banner::Kind::sniff(&data).is_some() {
        nds_banner::Banner::parse(&data).expect("parse banner")
    } else {
        nds_banner::Banner::from_rom(&data)
            .expect("parse banner")
            .expect("image has no banner")
    };
    for c in banner.crc_status().expect("crc") {
        println!(
            "{}: stored {:#06x} computed {:#06x} {}",
            c.slot.name(),
            c.stored,
            c.computed,
            if c.ok() { "ok" } else { "BAD" }
        );
    }
    for p in banner
        .export(std::path::Path::new(&args[1]))
        .expect("export")
    {
        println!("wrote {}", p.display());
    }
}
