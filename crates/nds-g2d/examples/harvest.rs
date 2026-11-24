//! Collect G2D image files (NCLR, NCPR, NCGR, NCBR, NSCR) from ROM images into a sample tree.
//!
//! Usage: `harvest <out_dir> <per_rom_cap> <title> <rom.nds>`
//!
//! Every filesystem file is decompressed when it is entirely one tagged stream, and NARC
//! archives are walked one level deep (members decompressed the same way). Matching files
//! are written as `<out_dir>/<SIG>/<title>/<file_id>[_<member>].bin`.
use std::collections::BTreeMap;
use std::path::Path;

const WANTED: [&[u8; 4]; 5] = [b"NCLR", b"NCPR", b"NCGR", b"NCBR", b"NSCR"];

fn unpack(data: &[u8]) -> Vec<u8> {
    match nds_compress::probe(data, nds_compress::DEFAULT_MAX_OUTPUT) {
        Some(out) => out.bytes,
        None => data.to_vec(),
    }
}

fn sig_of(data: &[u8]) -> Option<&'static [u8; 4]> {
    if !nds_nitro::looks_like_nitro(data) {
        return None;
    }
    let h = nds_nitro::read_header(data).ok()?;
    WANTED.into_iter().find(|w| h.signature.is(w))
}

/// Members of a NARC: FATB (start, end) pairs into the FIMG payload.
fn narc_members(data: &[u8]) -> Option<Vec<Vec<u8>>> {
    let f = nds_nitro::NitroFile::parse_expecting(data, b"NARC").ok()?;
    let fat = f.block(b"FATB")?.payload;
    let img = f.block(b"FIMG")?.payload;
    let n = u16::from_le_bytes([*fat.first()?, *fat.get(1)?]) as usize;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let o = 4 + i * 8;
        let e = fat.get(o..o + 8)?;
        let s = u32::from_le_bytes(e[0..4].try_into().ok()?) as usize;
        let t = u32::from_le_bytes(e[4..8].try_into().ok()?) as usize;
        out.push(img.get(s..t)?.to_vec());
    }
    Some(out)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_dir = Path::new(&args[1]);
    let cap: usize = args[2].parse().unwrap();
    let title = &args[3];
    let image = std::fs::read(&args[4]).expect("read rom");
    let fs = match nds_fs::FileSystem::parse(&image) {
        Ok(fs) => fs,
        Err(e) => {
            eprintln!("{title}: fs parse failed: {e}");
            return;
        }
    };
    let mut counts: BTreeMap<&'static [u8; 4], usize> = BTreeMap::new();
    let mut emit = |sig: &'static [u8; 4], name: String, bytes: &[u8]| {
        let c = counts.entry(sig).or_insert(0);
        if *c >= cap {
            return;
        }
        *c += 1;
        let dir = out_dir.join(std::str::from_utf8(sig).unwrap()).join(title);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), bytes).unwrap();
    };
    for f in fs.files() {
        if f.is_overlay() {
            continue;
        }
        let Ok(stored) = fs.data(&image, f.id) else {
            continue;
        };
        let data = unpack(stored);
        if let Some(sig) = sig_of(&data) {
            emit(sig, format!("{:05}.bin", f.id), &data);
        } else if let Some(members) = narc_members(&data) {
            for (i, m) in members.iter().enumerate() {
                let m = unpack(m);
                if let Some(sig) = sig_of(&m) {
                    emit(sig, format!("{:05}_{i:05}.bin", f.id), &m);
                }
            }
        }
    }
    let summary: Vec<String> = counts
        .iter()
        .map(|(k, v)| format!("{}={v}", std::str::from_utf8(*k).unwrap()))
        .collect();
    println!("{title}: {}", summary.join(" "));
}
