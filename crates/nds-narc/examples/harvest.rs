//! Corpus harvester (never run in CI): pull banners and NARC archives out of cartridge
//! images into a sample directory, deduplicated by content hash.
//!
//! ```sh
//! cargo run --release -p nds-narc --example harvest -- OUT_DIR [--max-narcs N] ROM.nds...
//! ```
//!
//! Writes `OUT_DIR/banner/<sha>.bnr` (exactly the banner's stored size) and
//! `OUT_DIR/narc/<sha>.narc`. Archives are found as plain files, inside tagged
//! compressed files (decoded with `nds-compress`), and nested inside other archives.
//! One line per image goes to `OUT_DIR/index.tsv`.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use nds_banner::Kind;
use nds_fs::FileSystem;
use nds_narc::{is_narc, Narc};
use sha2::{Digest, Sha256};

const MAX_DEPTH: usize = 4;

struct Harvest {
    out: PathBuf,
    seen: HashSet<String>,
    max_narcs: usize,
    narcs_this_rom: usize,
    new_narcs: usize,
    parse_failures: usize,
}

fn sha(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .take(12)
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Harvest {
    fn save(&mut self, dir: &str, ext: &str, data: &[u8]) -> bool {
        let h = sha(data);
        let key = format!("{dir}/{h}");
        if !self.seen.insert(key) {
            return false;
        }
        let p = self.out.join(dir).join(format!("{h}.{ext}"));
        if !p.exists() {
            std::fs::write(&p, data).unwrap();
        }
        true
    }

    /// Look at one file's bytes: save it if it is (or decodes to) an archive, recurse.
    fn scan(&mut self, data: &[u8], depth: usize) {
        if depth > MAX_DEPTH || self.narcs_this_rom >= self.max_narcs {
            return;
        }
        let decoded;
        let narc_bytes: &[u8] = if is_narc(data) {
            data
        } else if data.len() >= 4 && matches!(data[0], 0x10 | 0x11 | 0x24 | 0x28 | 0x30) {
            // Not `probe`: packers often leave a few bytes after the stream; the NARC
            // framing of the decoded bytes is the evidence instead.
            match nds_compress::decode(data, nds_compress::DEFAULT_MAX_OUTPUT).ok() {
                Some(out) if is_narc(&out.bytes) => {
                    decoded = out.bytes;
                    &decoded
                }
                _ => return,
            }
        } else {
            return;
        };
        self.narcs_this_rom += 1;
        if self.save("narc", "narc", narc_bytes) {
            self.new_narcs += 1;
        }
        match Narc::parse(narc_bytes) {
            Ok(narc) => {
                let members: Vec<Vec<u8>> = narc.members().map(|m| m.data.to_vec()).collect();
                for m in members {
                    self.scan(&m, depth + 1);
                }
            }
            Err(e) => {
                self.parse_failures += 1;
                eprintln!("  narc parse failure ({}): {e}", sha(narc_bytes));
            }
        }
    }
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: harvest OUT_DIR [--max-narcs N] ROM.nds...");
        std::process::exit(2);
    }
    let out = PathBuf::from(args.remove(0));
    let mut max_narcs = usize::MAX;
    if args.first().map(String::as_str) == Some("--max-narcs") {
        args.remove(0);
        max_narcs = args.remove(0).parse().unwrap();
    }
    for d in ["banner", "narc"] {
        std::fs::create_dir_all(out.join(d)).unwrap();
    }
    let mut h = Harvest {
        out: out.clone(),
        seen: HashSet::new(),
        max_narcs,
        narcs_this_rom: 0,
        new_narcs: 0,
        parse_failures: 0,
    };
    let mut index = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(out.join("index.tsv"))
        .unwrap();
    for rom in &args {
        harvest_rom(&mut h, Path::new(rom), &mut index);
    }
}

fn harvest_rom(h: &mut Harvest, rom: &Path, index: &mut std::fs::File) {
    let image = match std::fs::read(rom) {
        Ok(i) => i,
        Err(e) => {
            eprintln!("{}: {e}", rom.display());
            return;
        }
    };
    let header = match nds_rom::Header::parse(&image) {
        Ok(hd) => hd,
        Err(e) => {
            eprintln!("{}: {e}", rom.display());
            return;
        }
    };
    let release = nds_rom::release_key(&header, &image);
    let mut banner_note = String::from("none");
    let bo = header.banner_offset as usize;
    if bo != 0 && bo < image.len() {
        let data = &image[bo..];
        match Kind::sniff(data) {
            Some(kind) if data.len() >= kind.size() => {
                let b = &data[..kind.size()];
                h.save("banner", "bnr", b);
                banner_note = format!("{kind:?}:{}", sha(b));
            }
            _ => {
                let n = data.len().min(nds_banner::TWL_LEN);
                h.save("banner", "unknown", &data[..n]);
                banner_note = format!(
                    "unknown({:02x}{:02x}):{}",
                    data[0],
                    data.get(1).copied().unwrap_or(0),
                    sha(&data[..n])
                );
            }
        }
    }
    h.narcs_this_rom = 0;
    h.new_narcs = 0;
    h.parse_failures = 0;
    match FileSystem::parse(&image) {
        Ok(fs) => {
            for f in fs.files() {
                if let Ok(data) = fs.data(&image, f.id) {
                    h.scan(data, 0);
                }
            }
        }
        Err(e) => eprintln!("{}: filesystem: {e}", rom.display()),
    }
    writeln!(
        index,
        "{release}\t{banner_note}\t{}\t{}\t{}",
        h.narcs_this_rom, h.new_narcs, h.parse_failures
    )
    .unwrap();
    eprintln!(
        "{release}: banner {banner_note}, {} narcs ({} new, {} parse failures)",
        h.narcs_this_rom, h.new_narcs, h.parse_failures
    );
}
