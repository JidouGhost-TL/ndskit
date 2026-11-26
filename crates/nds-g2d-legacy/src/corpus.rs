//! Corpus survey shared by the corpus test and the export example: walk a harvest tree
//! `<root>/<group>/<release key>/<file>` (group = signature for framed files, extension
//! for raw ones), parse every file strictly, write it back and compare.
#[allow(unused_imports)]
use crate::prelude::*;

use alloc::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::{
    framed::{BgData, CountedPalette, ObjData, TilePalettes},
    FramedFile, NbfSet, NcFile, NcKind, NtfSet, RawCharacters, RawPalette, RawPaletteIndex,
    RawScreen, RawTexels,
};

/// Per-group tallies.
#[derive(Debug, Default, Clone)]
pub struct Tally {
    pub files: usize,
    pub titles: alloc::collections::BTreeSet<String>,
    /// Parsed strictly and wrote back byte-identically.
    pub exact: usize,
    /// Rejected by the strict parser (with reasons).
    pub rejected: Vec<(PathBuf, String)>,
    /// Parsed but wrote back differently (always a bug).
    pub mismatched: Vec<PathBuf>,
    /// Variant counters (format versions, block layouts, inferred kinds).
    pub variants: BTreeMap<String, usize>,
}

impl Tally {
    fn variant(&mut self, k: impl Into<String>) {
        *self.variants.entry(k.into()).or_default() += 1;
    }
}

pub fn files_in(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for t in rd.flatten() {
        let key = t.file_name().to_string_lossy().into_owned();
        if let Ok(fs) = std::fs::read_dir(t.path()) {
            for f in fs.flatten() {
                out.push((key.clone(), f.path()));
            }
        }
    }
    out.sort();
    out
}

fn check(t: &mut Tally, path: &Path, data: &[u8], r: Result<Vec<u8>, String>) -> bool {
    match r {
        Ok(back) if back == data => {
            t.exact += 1;
            true
        }
        Ok(_) => {
            t.mismatched.push(path.to_path_buf());
            false
        }
        Err(e) => {
            t.rejected.push((path.to_path_buf(), e));
            false
        }
    }
}

/// Run the survey over `root`. Returns tallies by group.
pub fn survey(root: &Path) -> BTreeMap<String, Tally> {
    let mut out: BTreeMap<String, Tally> = BTreeMap::new();
    let Ok(groups) = std::fs::read_dir(root) else {
        return out;
    };
    let mut groups: Vec<_> = groups
        .flatten()
        .map(|g| g.file_name().to_string_lossy().into_owned())
        .collect();
    groups.sort();
    for g in groups {
        // Files that only share an extension with a format here (no NITRO header, no
        // ntexconv extension) are out of scope: surveyed under `foreign:`.
        let raw_ext = ["nbfp", "nbfc", "nbfs", "ntft", "ntfp", "ntfi"];
        if g.chars().any(|c| c.is_ascii_lowercase()) && !raw_ext.contains(&g.as_str()) {
            let mut t = Tally::default();
            for (key, _) in files_in(&root.join(&g)) {
                t.files += 1;
                t.titles.insert(key.chars().take(4).collect());
            }
            out.insert(format!("foreign:{g}"), t);
            continue;
        }
        let dir = root.join(&g);
        let mut t = Tally::default();
        for (key, path) in files_in(&dir) {
            let Ok(data) = std::fs::read(&path) else {
                continue;
            };
            t.files += 1;
            t.titles.insert(key.chars().take(4).collect());
            survey_one(&g, &path, &data, &mut t);
        }
        out.insert(g, t);
    }
    survey_sets(root, &mut out);
    out
}

fn survey_one(group: &str, path: &Path, data: &[u8], t: &mut Tally) {
    let is_nc = group
        .as_bytes()
        .try_into()
        .ok()
        .and_then(|s: [u8; 4]| NcKind::from_signature(&s))
        .is_some();
    let res: Result<Vec<u8>, String> = match group {
        _ if is_nc => NcFile::parse(data).map_err(|e| e.to_string()).map(|f| {
            let layout: Vec<String> = f
                .blocks
                .iter()
                .map(|b| String::from_utf8_lossy(&b.kind()).trim().to_string())
                .collect();
            t.variant(format!("v{:#06x} {}", f.frame.version, layout.join(" ")));
            let _ = crate::json::nc_to_json(&f);
            f.to_bytes()
        }),
        "nbfp" | "ntfp" => {
            if group == "ntfp" && data.is_empty() {
                t.variant("empty");
                Ok(Vec::new())
            } else {
                RawPalette::parse(data)
                    .map(|p| p.to_bytes())
                    .map_err(|e| e.to_string())
            }
        }
        "nbfc" => RawCharacters::parse(data)
            .map(|p| p.to_bytes())
            .map_err(|e| e.to_string()),
        "nbfs" => RawScreen::parse(data)
            .map(|p| p.to_bytes())
            .map_err(|e| e.to_string()),
        "ntft" => RawTexels::parse(data)
            .map(|p| p.to_bytes())
            .map_err(|e| e.to_string()),
        "ntfi" => RawPaletteIndex::parse(data)
            .map(|p| p.to_bytes())
            .map_err(|e| e.to_string()),
        _ => FramedFile::parse(data)
            .map_err(|e| e.to_string())
            .and_then(|f| {
                t.variant(format!(
                    "v{:#06x} hs{} {}",
                    f.header.version,
                    f.header.header_size,
                    if f.blocks().is_empty() {
                        "opaque"
                    } else {
                        "blocks"
                    }
                ));
                typed_framed(&f, t)?;
                Ok(f.to_bytes())
            }),
    };
    check(t, path, data, res);
}

/// The corpus-derived typed blocks of NTPL/NTBG must re-encode exactly.
fn typed_framed(f: &FramedFile, t: &mut Tally) -> Result<(), String> {
    for b in f.blocks() {
        match (&f.header.signature.0, &b.kind.0) {
            (b"NTPL" | b"NTBG", b"PALT") => {
                let p = CountedPalette::parse(&b.payload).map_err(|e| format!("PALT: {e}"))?;
                if p.to_bytes() != b.payload {
                    return Err("PALT re-encode".into());
                }
            }
            (b"NTBG", b"BGDT") => {
                let g = BgData::parse(&b.payload).map_err(|e| format!("BGDT: {e}"))?;
                if g.to_bytes() != b.payload {
                    return Err("BGDT re-encode".into());
                }
                t.variant(format!("BGDT bpp{} entry{}", g.bpp_code, g.entry_bytes));
            }
            (b"NTBG", b"OBJD") => {
                let g = ObjData::parse(&b.payload).map_err(|e| format!("OBJD: {e}"))?;
                if g.to_bytes() != b.payload {
                    return Err("OBJD re-encode".into());
                }
                t.variant(format!("OBJD format{:#x}", g.format));
            }
            (b"NTBG", b"DFPL") => {
                let g = TilePalettes::parse(&b.payload).map_err(|e| format!("DFPL: {e}"))?;
                if g.to_bytes() != b.payload {
                    return Err("DFPL re-encode".into());
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The stem (file name without the final extension).
pub fn stem(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Sets keyed by `(release key, stem)`.
pub type SetMap<T> = BTreeMap<(String, String), T>;

/// NBF and NTF sets keyed by `(release key, stem)`.
pub fn raw_sets(root: &Path) -> (SetMap<NbfSet>, SetMap<NtfSet>) {
    let mut nbf: BTreeMap<(String, String), NbfSet> = BTreeMap::new();
    let mut ntf: BTreeMap<(String, String), NtfSet> = BTreeMap::new();
    for ext in ["nbfp", "nbfc", "nbfs", "ntft", "ntfp", "ntfi"] {
        for (key, path) in files_in(&root.join(ext)) {
            let Ok(d) = std::fs::read(&path) else {
                continue;
            };
            let k = (key, stem(&path));
            match ext {
                "nbfp" => nbf.entry(k).or_default().palette = RawPalette::parse(&d).ok(),
                "nbfc" => nbf.entry(k).or_default().characters = RawCharacters::parse(&d).ok(),
                "nbfs" => nbf.entry(k).or_default().screen = RawScreen::parse(&d).ok(),
                "ntft" => ntf.entry(k).or_default().texels = RawTexels::parse(&d).ok(),
                "ntfp" => ntf.entry(k).or_default().palette = Some(d),
                _ => ntf.entry(k).or_default().index = RawPaletteIndex::parse(&d).ok(),
            }
        }
    }
    (nbf, ntf)
}

fn survey_sets(root: &Path, out: &mut BTreeMap<String, Tally>) {
    let (nbf, ntf) = raw_sets(root);
    let mut t = Tally::default();
    for ((key, s), set) in &nbf {
        if set.characters.is_none() && set.screen.is_none() {
            continue;
        }
        t.files += 1;
        t.titles.insert(key.chars().take(4).collect());
        match set.infer() {
            Ok(shape) => {
                t.variant(format!("{} {:?}", shape.kind.name(), shape.bpp));
                t.exact += 1;
                match set.render(&shape) {
                    Ok(_) => t.variant("rendered"),
                    Err(e) => t.variant(format!("not rendered: {e}")),
                }
            }
            Err(e) => t
                .rejected
                .push((PathBuf::from(format!("{key}/{s}")), e.to_string())),
        }
    }
    out.insert("set:nbf".into(), t);
    let mut t = Tally::default();
    for ((key, s), set) in &ntf {
        if set.texels.is_none() {
            continue;
        }
        t.files += 1;
        t.titles.insert(key.chars().take(4).collect());
        match set.infer() {
            Ok(shape) => {
                t.variant(shape.format.name());
                match set.render(&shape) {
                    Ok(_) => t.exact += 1,
                    Err(e) => t
                        .rejected
                        .push((PathBuf::from(format!("{key}/{s}")), e.to_string())),
                }
            }
            Err(e) => t
                .rejected
                .push((PathBuf::from(format!("{key}/{s}")), e.to_string())),
        }
    }
    out.insert("set:ntf".into(), t);
}
