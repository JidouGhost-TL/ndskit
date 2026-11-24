//! Render a harvest tree to PNG/JSON: `cargo run --release -p nds-g2d-legacy --example
//! export -- <harvest root> <out dir> [per-title limit]`.
//!
//! NITRO-CHARACTER files are paired through their `LINK` names (ncg→ncl, nsc→ncg,
//! nce→ncg); NBF/NTF sets by base name.
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use nds_g2d::{palette_swatch, to_png, PaletteOptions};
use nds_g2d_legacy::corpus::{files_in, raw_sets, stem};
use nds_g2d_legacy::render::{render_bgdt, render_cell, render_ncg, render_nsc};
use nds_g2d_legacy::{json::nc_to_json, BgData, CountedPalette, FramedFile, NcFile};

fn link_base(f: &NcFile) -> Option<String> {
    let t = f.link()?.as_lossy_str();
    let b = t.rsplit(['/', '\\']).next()?.to_string();
    Some(b.rsplit_once('.').map_or(b.clone(), |(s, _)| s.to_string()))
}

/// Files of one group and title, by stem without directory prefix.
fn by_base(root: &Path, group: &str) -> BTreeMap<String, Vec<(String, PathBuf)>> {
    let mut m: BTreeMap<String, Vec<(String, PathBuf)>> = BTreeMap::new();
    for (key, p) in files_in(&root.join(group)) {
        m.entry(key).or_default().push((stem(&p), p));
    }
    m
}

fn find<'a>(files: Option<&'a Vec<(String, PathBuf)>>, base: &str) -> Option<&'a PathBuf> {
    let files = files?;
    let want = base.to_ascii_lowercase();
    files.iter().find_map(|(s, p)| {
        let s = s.to_ascii_lowercase();
        let tail = s.rsplit("__").next().unwrap_or(&s);
        (tail == want).then_some(p)
    })
}

fn save(path: &Path, png: Vec<u8>, index: &mut String, note: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, png).unwrap();
    let _ = writeln!(index, "{}\t{note}", path.display());
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let root = PathBuf::from(&args[1]);
    let out = PathBuf::from(&args[2]);
    let limit: usize = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(4);
    let opts = PaletteOptions::default();
    let mut index = String::new();
    let ncl = by_base(&root, "NCCL");
    let ncg = by_base(&root, "NCCG");
    let load = |p: &PathBuf| NcFile::parse(&std::fs::read(p).ok()?).ok();
    // The LINK target first, then a file with the same base name (some titles ship
    // renamed palettes).
    let colors_of = |key: &str, f: &NcFile, own: &str| -> Vec<u16> {
        link_base(f)
            .and_then(|b| find(ncl.get(key), &b))
            .or_else(|| find(ncl.get(key), own.rsplit("__").next().unwrap_or(own)))
            .and_then(load)
            .and_then(|l| l.palette().map(|p| p.colors.clone()))
            .unwrap_or_else(|| nds_g2d_legacy::render::gray_ramp(nds_g2d::Bpp::Eight))
    };
    // ncg sheets and ncl swatches
    for (key, files) in &ncg {
        for (s, p) in files.iter().take(limit) {
            let Some(f) = load(p) else { continue };
            let colors = colors_of(key, &f, s);
            if let Ok(r) = render_ncg(&f, &colors, opts) {
                let note = format!("ncg sheet, palette link {:?}", link_base(&f));
                save(
                    &out.join("ncg").join(key).join(format!("{s}.png")),
                    to_png(&r.image).unwrap(),
                    &mut index,
                    &note,
                );
            }
        }
    }
    for (key, files) in &ncl {
        for (s, p) in files.iter().take(limit) {
            let Some(f) = load(p) else { continue };
            if let Some(pal) = f.palette() {
                let img = palette_swatch(&pal.colors, 8).unwrap();
                save(
                    &out.join("ncl").join(key).join(format!("{s}.png")),
                    to_png(&img).unwrap(),
                    &mut index,
                    "ncl swatch",
                );
            }
        }
    }
    // nsc screens
    for (key, files) in &by_base(&root, "NCSC") {
        for (s, p) in files.iter().take(limit) {
            let Some(f) = load(p) else { continue };
            let Some(g) = link_base(&f)
                .and_then(|b| find(ncg.get(key), &b))
                .or_else(|| find(ncg.get(key), s.rsplit("__").next().unwrap_or(s)))
                .and_then(load)
            else {
                continue;
            };
            let colors = colors_of(key, &g, s);
            if let Ok(r) = render_nsc(&f, &g, &colors, opts) {
                let note = format!(
                    "nsc screen, missing chars {} colors {}",
                    r.missing_chars, r.missing_colors
                );
                save(
                    &out.join("nsc").join(key).join(format!("{s}.png")),
                    to_png(&r.image).unwrap(),
                    &mut index,
                    &note,
                );
                let j = serde_json::to_string_pretty(&nc_to_json(&f)).unwrap();
                std::fs::write(out.join("nsc").join(key).join(format!("{s}.json")), j).unwrap();
            }
        }
    }
    // nce cells (first 12 cells of each file) and nmc JSON
    for (key, files) in &by_base(&root, "NCOB") {
        for (s, p) in files.iter().take(limit) {
            let Some(f) = load(p) else { continue };
            let g = link_base(&f)
                .and_then(|b| find(ncg.get(key), &b))
                .or_else(|| find(ncg.get(key), s.rsplit("__").next().unwrap_or(s)))
                .and_then(load);
            let colors = g
                .as_ref()
                .map(|g| colors_of(key, g, s))
                .unwrap_or_else(|| nds_g2d_legacy::render::gray_ramp(nds_g2d::Bpp::Eight));
            let n = f.cells().map_or(0, |c| c.cells.len());
            let dir = out.join("nce").join(key).join(s);
            let one_d = f.mode().is_some_and(|m| m.mapping.is_1d());
            if !one_d && g.is_none() {
                continue; // 2D cells draw from the ncg sheet, which is not shipped
            }
            for i in 0..n.min(12) {
                if let Ok(r) = render_cell(&f, i, g.as_ref(), &colors, opts) {
                    let note = format!(
                        "nce cell {i}, mapping {:?}, missing chars {}",
                        f.mode().map(|m| m.mapping),
                        r.missing_chars
                    );
                    save(
                        &dir.join(format!("cell{i:03}.png")),
                        to_png(&r.image).unwrap(),
                        &mut index,
                        &note,
                    );
                }
            }
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("nce.json"),
                serde_json::to_string_pretty(&nc_to_json(&f)).unwrap(),
            )
            .unwrap();
        }
    }
    for (key, files) in &by_base(&root, "NCMC") {
        for (s, p) in files {
            let Some(f) = load(p) else { continue };
            let dir = out.join("nmc").join(key);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join(format!("{s}.json")),
                serde_json::to_string_pretty(&nc_to_json(&f)).unwrap(),
            )
            .unwrap();
            let _ = writeln!(
                index,
                "{}\tnmc JSON",
                dir.join(format!("{s}.json")).display()
            );
        }
    }
    // NBF / NTF sets
    let (nbf, ntf) = raw_sets(&root);
    let mut per: BTreeMap<String, usize> = BTreeMap::new();
    for ((key, s), set) in &nbf {
        let Ok(shape) = set.infer() else { continue };
        let c = per
            .entry(format!("nbf{key}{}", shape.kind.name()))
            .or_default();
        if *c >= limit.min(2) {
            continue;
        }
        *c += 1;
        if let Ok(r) = set.render(&shape) {
            let note = format!(
                "nbf {} {:?} {}x{} | {}",
                shape.kind.name(),
                shape.bpp,
                shape.width,
                shape.height,
                shape.notes.join("; ")
            );
            save(
                &out.join("nbf").join(key).join(format!("{s}.png")),
                to_png(&r.image).unwrap(),
                &mut index,
                &note,
            );
        }
    }
    let mut per: BTreeMap<String, usize> = BTreeMap::new();
    for ((key, s), set) in &ntf {
        let Ok(shape) = set.infer() else { continue };
        let c = per
            .entry(format!("ntf{key}{}", shape.format.name()))
            .or_default();
        if *c >= limit.min(2) {
            continue;
        }
        *c += 1;
        if let Ok(img) = set.render(&shape) {
            let note = format!(
                "ntf {} {}x{} | {}",
                shape.format.name(),
                shape.width,
                shape.height,
                shape.notes.join("; ")
            );
            save(
                &out.join("ntf").join(key).join(format!("{s}.png")),
                to_png(&img).unwrap(),
                &mut index,
                &note,
            );
        }
    }
    // NTBG / NTPL and the other framed files
    for g in [
        "NTBG", "NTPL", "NTTX", "GRPH", "BXML", "DSFT", "SE3B", "NTPG", "NTMC", "NTLI", "NCCC",
        "NCAO",
    ] {
        let mut n_per: BTreeMap<String, usize> = BTreeMap::new();
        for (key, p) in files_in(&root.join(g)) {
            let c = n_per.entry(key.clone()).or_default();
            if *c >= limit {
                continue;
            }
            *c += 1;
            let Ok(f) = FramedFile::parse(&std::fs::read(&p).unwrap()) else {
                continue;
            };
            let s = stem(&p);
            let dir = out.join("framed").join(g).join(&key);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join(format!("{s}.json")),
                serde_json::to_string_pretty(&f.to_json()).unwrap(),
            )
            .unwrap();
            let pal = f
                .block(b"PALT")
                .and_then(|b| CountedPalette::parse(&b.payload).ok());
            if let Some(pal) = &pal {
                if g == "NTPL" {
                    save(
                        &dir.join(format!("{s}.png")),
                        to_png(&palette_swatch(&pal.colors, 8).unwrap()).unwrap(),
                        &mut index,
                        "NTPL palette (corpus-derived)",
                    );
                }
            }
            if let Some(bg) = f
                .block(b"BGDT")
                .and_then(|b| BgData::parse(&b.payload).ok())
            {
                let colors = pal
                    .map(|p| p.colors)
                    .unwrap_or_else(|| nds_g2d_legacy::render::gray_ramp(bg.bpp()));
                if let Ok(r) = render_bgdt(&bg, &colors, opts) {
                    let note = format!(
                        "NTBG BGDT (corpus-derived) bpp{} entry{} missing chars {}",
                        bg.bpp_code, bg.entry_bytes, r.missing_chars
                    );
                    save(
                        &dir.join(format!("{s}.png")),
                        to_png(&r.image).unwrap(),
                        &mut index,
                        &note,
                    );
                }
            }
        }
    }
    std::fs::write(out.join("renders.txt"), index).unwrap();
    println!("done");
}
