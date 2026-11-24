//! Corpus helper: copy every SDAT out of a cartridge image.
//!
//! `find_sdat <image.nds> <out-dir> <prefix>` writes `<prefix>__<n>.sdat` for each
//! filesystem file that is an SDAT, either stored raw or as one tagged compressed stream.
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (image_path, out_dir, prefix) = (&args[1], Path::new(&args[2]), &args[3]);
    let image = std::fs::read(image_path).expect("read image");
    let fs = match nds_fs::FileSystem::parse(&image) {
        Ok(fs) => fs,
        Err(e) => {
            eprintln!("{prefix}: filesystem: {e}");
            return;
        }
    };
    let mut n = 0;
    for f in fs.files() {
        let Ok(data) = fs.data(&image, f.id) else {
            continue;
        };
        let bytes = if data.starts_with(b"SDAT") {
            data.to_vec()
        } else if data.len() > 4 && data.len() < (64 << 20) {
            match nds_compress::probe(data, 128 << 20) {
                Some(out) if out.bytes.starts_with(b"SDAT") => out.bytes,
                _ => continue,
            }
        } else {
            continue;
        };
        std::fs::write(out_dir.join(format!("{prefix}__{n}.sdat")), &bytes).expect("write");
        println!(
            "{prefix}\t{}\t{}",
            f.path.as_deref().unwrap_or("?"),
            bytes.len()
        );
        n += 1;
    }
}
