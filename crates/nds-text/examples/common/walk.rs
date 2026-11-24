//! Shared ROM walker for the examples: every data file, tagged-decompressed, NARC members
//! recursed, plus the chunked `LZ77` wrapper some titles put on message resources
//! (corpus-derived: `"LZ77"`, `0xF7`, u24 total size, u16 cumulative chunk end offsets
//! for each 4 KiB of output, then per-chunk tagged LZ streams or `00 <u24 len>` stored
//! chunks).
#![allow(dead_code)]

pub struct Blob {
    pub path: String,
    /// Decoding steps applied, e.g. `raw+tag10+narc`.
    pub wrap: String,
    pub data: Vec<u8>,
}

pub fn lz77_chunked(d: &[u8]) -> Option<Vec<u8>> {
    if d.get(..5)? != b"LZ77\xF7" {
        return None;
    }
    let total = u32::from_le_bytes([d[5], d[6], d[7], 0]) as usize;
    let n = total.div_ceil(4096);
    let base = 8 + 2 * n;
    let mut prev = 0usize;
    let mut out = Vec::with_capacity(total);
    for i in 0..n {
        let end = u16::from_le_bytes([*d.get(8 + 2 * i)?, *d.get(9 + 2 * i)?]) as usize;
        let c = d.get(base + prev..base + end)?;
        if *c.first()? == 0 {
            let len = u32::from_le_bytes([c[1], c[2], c[3], 0]) as usize;
            out.extend_from_slice(c.get(4..4 + len)?);
        } else {
            out.extend(nds_compress::decode(c, 1 << 16).ok()?.bytes);
        }
        prev = end;
    }
    (out.len() == total).then_some(out)
}

fn rec(data: &[u8], path: &str, wrap: &str, depth: usize, out: &mut Vec<Blob>) {
    if depth < 4 {
        if nds_narc::is_narc(data) {
            if let Ok(n) = nds_narc::Narc::parse(data) {
                for m in n.members() {
                    let p = match m.path {
                        Some(p) => format!("{path}#{p}"),
                        None => format!("{path}#{}", m.id),
                    };
                    rec(m.data, &p, &format!("{wrap}+narc"), depth + 1, out);
                }
                return;
            }
        }
        if let Some(o) = nds_compress::probe(data, nds_compress::DEFAULT_MAX_OUTPUT) {
            rec(
                &o.bytes,
                path,
                &format!("{wrap}+tag{:02x}", data[0]),
                depth + 1,
                out,
            );
            return;
        }
        if let Some(o) = lz77_chunked(data) {
            rec(&o, path, &format!("{wrap}+lz77chunked"), depth + 1, out);
            return;
        }
    }
    out.push(Blob {
        path: path.to_string(),
        wrap: wrap.to_string(),
        data: data.to_vec(),
    });
}

/// Every data blob of a ROM image (overlays excluded).
pub fn blobs(image: &[u8]) -> Result<Vec<Blob>, String> {
    let fs = nds_fs::FileSystem::parse(image).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for f in fs.files() {
        if f.is_overlay() {
            continue;
        }
        let Ok(d) = fs.data(image, f.id) else {
            continue;
        };
        rec(d, &f.display_path(), "raw", 0, &mut out);
    }
    Ok(out)
}

pub fn read_input(src: &str) -> Vec<u8> {
    use std::io::Read;
    if src == "-" {
        let mut v = Vec::new();
        std::io::stdin().read_to_end(&mut v).expect("read stdin");
        v
    } else {
        std::fs::read(src).expect("read input")
    }
}

pub fn ext_of(path: &str) -> String {
    let name = path.rsplit(['/', '#']).next().unwrap_or("");
    match name.rsplit_once('.') {
        Some((_, e)) if !e.is_empty() && e.len() <= 8 => e.to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Census-style magic key: 4 printable ASCII bytes, else `hex:` of the first 4 bytes.
pub fn magic_key(d: &[u8]) -> String {
    let m = &d[..d.len().min(4)];
    if m.len() == 4 && m.iter().all(|&c| (0x20..0x7F).contains(&c)) {
        String::from_utf8_lossy(m).into_owned()
    } else {
        format!(
            "hex:{}",
            m.iter().map(|b| format!("{b:02x}")).collect::<String>()
        )
    }
}
