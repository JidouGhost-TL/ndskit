//! Shared ROM walk for the example tools: every FAT file, decompressed when it is one
//! tagged stream, with NARC archives opened recursively by a plain block walk.
#![allow(dead_code)]

use nds_compress::{probe, DEFAULT_MAX_OUTPUT};
use nds_fs::FileSystem;
use nds_nitro::NitroFile;

/// One file reached by the walk.
pub struct Item {
    /// Container path: the FNT path, then `#index` for each NARC member level.
    pub path: String,
    /// The (decompressed) bytes.
    pub data: Vec<u8>,
    /// Index of the enclosing container's member list in [`walk`]'s output groups.
    pub group: usize,
}

fn decode(raw: &[u8]) -> Vec<u8> {
    match probe(raw, DEFAULT_MAX_OUTPUT) {
        Some(out) => out.bytes,
        None => raw.to_vec(),
    }
}

/// NARC members by a simple block walk (BTAF offsets into GMIF).
fn narc_members(data: &[u8]) -> Option<Vec<Vec<u8>>> {
    let f = NitroFile::parse_expecting(data, b"NARC").ok()?;
    let fat = f.block(b"BTAF")?.payload;
    let img = f.block(b"GMIF")?.payload;
    if fat.len() < 4 {
        return None;
    }
    let n = u16::from_le_bytes([fat[0], fat[1]]) as usize;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let o = 4 + i * 8;
        let e = fat.get(o..o + 8)?;
        let s = u32::from_le_bytes([e[0], e[1], e[2], e[3]]) as usize;
        let t = u32::from_le_bytes([e[4], e[5], e[6], e[7]]) as usize;
        out.push(img.get(s..t)?.to_vec());
    }
    Some(out)
}

fn push(
    items: &mut Vec<Item>,
    groups: &mut usize,
    path: String,
    data: Vec<u8>,
    group: usize,
    depth: u32,
) {
    if depth < 4 {
        if let Some(members) = narc_members(&data) {
            *groups += 1;
            let g = *groups;
            for (i, m) in members.into_iter().enumerate() {
                let d = decode(&m);
                push(items, groups, format!("{path}#{i}"), d, g, depth + 1);
            }
            return;
        }
    }
    items.push(Item { path, data, group });
}

/// Walk an image. Files in the same directory share group 0 per directory; NARC
/// members share their archive's group.
pub fn walk(image: &[u8]) -> Vec<Item> {
    let Ok(fs) = FileSystem::parse(image) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    let mut groups = 0usize;
    let mut dir_groups: std::collections::HashMap<String, usize> = Default::default();
    for f in fs.files() {
        let Some(path) = f.path.clone() else { continue };
        let Ok(raw) = fs.data(image, f.id) else {
            continue;
        };
        let dir = path
            .rsplit_once('/')
            .map(|(d, _)| d.to_string())
            .unwrap_or_default();
        let g = *dir_groups.entry(dir).or_insert_with(|| {
            groups += 1;
            groups
        });
        let d = decode(raw);
        push(&mut items, &mut groups, path, d, g, 0);
    }
    items
}

/// Signature as read (multi-char constant reading, e.g. `NCER`).
pub fn sig(data: &[u8]) -> Option<[u8; 4]> {
    if data.len() < 16 || data[4..6] != [0xFF, 0xFE] {
        return None;
    }
    Some([data[3], data[2], data[1], data[0]])
}
