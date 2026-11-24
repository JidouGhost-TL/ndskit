//! `narc ls ARCHIVE` | `narc extract ARCHIVE OUT_DIR` | `narc manifest ARCHIVE`.
//!
//! Tagged-compressed archives are decoded first.

fn load(path: &str) -> nds_narc::Narc {
    let data = std::fs::read(path).expect("read archive");
    let data = if nds_narc::is_narc(&data) {
        data
    } else {
        nds_compress::decode(&data, nds_compress::DEFAULT_MAX_OUTPUT)
            .expect("not a NARC and not a tagged compressed stream")
            .bytes
    };
    nds_narc::Narc::parse(&data).expect("parse archive")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["ls", a] => {
            let n = load(a);
            for m in n.members() {
                println!(
                    "{:5}\t{:#010x}\t{:8}\t{}",
                    m.id,
                    m.start,
                    m.data.len(),
                    m.path.unwrap_or("-")
                );
            }
        }
        ["extract", a, out] => {
            let n = load(a);
            let count = n.extract(std::path::Path::new(out)).expect("extract");
            println!("{count} files");
        }
        ["manifest", a] => {
            println!(
                "{}",
                serde_json::to_string_pretty(&load(a).manifest()).unwrap()
            );
        }
        _ => {
            eprintln!(
                "usage: narc ls ARCHIVE | narc extract ARCHIVE OUT_DIR | narc manifest ARCHIVE"
            );
            std::process::exit(2);
        }
    }
}
