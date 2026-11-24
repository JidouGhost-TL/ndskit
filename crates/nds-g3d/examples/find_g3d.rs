//! Corpus helper: copy BMD0/BTX0 files out of a cartridge image.
//!
//! `find_g3d <image.nds> <out-dir> <prefix> [max-per-kind]` writes `<prefix>__<n>.nsbmd` /
//! `.nsbtx` for every filesystem file (or NARC member) that is a G3D model or texture file,
//! stored raw or as one tagged compressed stream. Duplicate contents are skipped.
use std::collections::HashSet;
use std::path::Path;

fn unpack(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 16 {
        return None;
    }
    if &data[0..4] == b"BMD0" || &data[0..4] == b"BTX0" || &data[0..4] == b"NARC" {
        return Some(data.to_vec());
    }
    // some titles wrap the LZ stream in a 4-byte "LZ77" magic
    let data = if data.starts_with(b"LZ77") {
        &data[4..]
    } else {
        data
    };
    if data.len() < (32 << 20) {
        if let Some(out) = nds_compress::probe(data, 64 << 20) {
            let b = out.bytes;
            if b.len() >= 16 && (&b[0..4] == b"BMD0" || &b[0..4] == b"BTX0" || &b[0..4] == b"NARC")
            {
                return Some(b);
            }
        }
    }
    None
}

fn narc_members(data: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let Ok(file) = nds_nitro::NitroFile::parse(data) else {
        return out;
    };
    let (Some(fat), Some(img)) = (file.block(b"BTAF"), file.block(b"GMIF")) else {
        return out;
    };
    let p = fat.payload;
    if p.len() < 4 {
        return out;
    }
    let n = u16::from_le_bytes([p[0], p[1]]) as usize;
    for i in 0..n {
        let o = 4 + i * 8;
        if o + 8 > p.len() {
            break;
        }
        let s = u32::from_le_bytes(p[o..o + 4].try_into().unwrap()) as usize;
        let e = u32::from_le_bytes(p[o + 4..o + 8].try_into().unwrap()) as usize;
        if s <= e && e <= img.payload.len() {
            out.push(img.payload[s..e].to_vec());
        }
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (image_path, out_dir, prefix) = (&args[1], Path::new(&args[2]), &args[3]);
    let max: usize = args
        .get(4)
        .and_then(|s| s.parse().ok())
        .unwrap_or(usize::MAX);
    let image = std::fs::read(image_path).expect("read image");
    let fs = match nds_fs::FileSystem::parse(&image) {
        Ok(fs) => fs,
        Err(e) => {
            eprintln!("{prefix}: filesystem: {e}");
            return;
        }
    };
    let mut seen = HashSet::new();
    let (mut nmd, mut ntx, mut n) = (0usize, 0usize, 0usize);
    let mut emit = |bytes: Vec<u8>, path: &str, nmd: &mut usize, ntx: &mut usize| {
        let ext = match &bytes[0..4] {
            b"BMD0" if *nmd < max => {
                *nmd += 1;
                "nsbmd"
            }
            b"BTX0" if *ntx < max => {
                *ntx += 1;
                "nsbtx"
            }
            _ => return,
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&bytes, &mut h);
        if !seen.insert(std::hash::Hasher::finish(&h)) {
            return;
        }
        std::fs::write(out_dir.join(format!("{prefix}__{n}.{ext}")), &bytes).expect("write");
        println!("{prefix}\t{n}\t{ext}\t{path}\t{}", bytes.len());
        n += 1;
    };
    for f in fs.files() {
        if nmd >= max && ntx >= max {
            break;
        }
        let Ok(data) = fs.data(&image, f.id) else {
            continue;
        };
        let Some(bytes) = unpack(data) else { continue };
        let path = f.path.clone().unwrap_or_else(|| format!("#{}", f.id));
        if &bytes[0..4] == b"NARC" {
            for (i, m) in narc_members(&bytes).into_iter().enumerate() {
                if let Some(b) = unpack(&m) {
                    if &b[0..4] != b"NARC" {
                        emit(b, &format!("{path}/{i}"), &mut nmd, &mut ntx);
                    }
                }
            }
        } else {
            emit(bytes, &path, &mut nmd, &mut ntx);
        }
    }
}
