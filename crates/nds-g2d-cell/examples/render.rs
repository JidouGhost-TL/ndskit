//! Render cells and cell-animation frames found in a ROM image.
//!
//! `cargo run --release --example render -- <rom.nds> <out-dir> <label> [max-ncer] [path-filter]`
//!
//! Every NCER is paired with character and palette data from the same directory or NARC:
//! a file with the same stem first, otherwise the nearest candidates, keeping the
//! character file that leaves the fewest characters missing. A cell animation (NANR)
//! with the same stem, or the next one after the NCER, is rendered frame by frame.
//! Writes `cells/cell_NNNN.png`, `anim/seqNNN_fNNN.png`, the JSON exports and a
//! `pairing.json` per NCER.

mod common;

use nds_g2d::{CharacterFile, PaletteFile};
use nds_g2d_cell::render::{self, Graphics};
use std::path::Path;

fn stem(p: &str) -> String {
    let last = p.rsplit('/').next().unwrap_or(p);
    let s = last.split('.').next().unwrap_or(last).to_lowercase();
    for suf in [
        "_ncer", "_ncgr", "_nclr", "_nanr", "_ncbr", "_nmcr", "_nmar",
    ] {
        if let Some(t) = s.strip_suffix(suf) {
            return t.to_string();
        }
    }
    s
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let image = std::fs::read(&args[1]).expect("read rom");
    let out = Path::new(&args[2]).join(&args[3]);
    let max_ncer: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(6);
    let filter = args.get(5).cloned().unwrap_or_default();
    let items = common::walk(&image);
    let sig =
        |i: &common::Item| common::sig(&i.data).map(|s| String::from_utf8_lossy(&s).to_string());
    let mut done = 0;
    for (k, item) in items.iter().enumerate() {
        if done >= max_ncer {
            break;
        }
        if sig(item).as_deref() != Some("NCER") || !item.path.contains(&filter) {
            continue;
        }
        let Ok(ncer) = nds_g2d_cell::parse_ncer(&item.data) else {
            continue;
        };
        if ncer.bank.cells.is_empty() {
            continue;
        }
        let group: Vec<usize> = (0..items.len())
            .filter(|&j| items[j].group == item.group)
            .collect();
        let pick = |want: &str| -> Vec<usize> {
            let mut c: Vec<usize> = group
                .iter()
                .copied()
                .filter(|&j| sig(&items[j]).as_deref() == Some(want))
                .collect();
            c.sort_by_key(|&j| {
                let same = stem(&items[j].path) == stem(&item.path);
                (!same, (j as i64 - k as i64).unsigned_abs())
            });
            c
        };
        let ncgrs = pick("NCGR");
        let nclrs = pick("NCLR");
        let Some(&pl) = nclrs.first() else { continue };
        let Ok(pal) = PaletteFile::parse(&items[pl].data) else {
            continue;
        };
        let mut best: Option<(usize, usize, CharacterFile)> = None;
        for &g in ncgrs.iter().take(6) {
            let Ok(cf) = CharacterFile::parse(&items[g].data) else {
                continue;
            };
            let gfx = Graphics {
                chars: cf.characters(),
                palette: pal.palette(),
            };
            let missing: usize = (0..ncer.bank.cells.len())
                .filter_map(|c| render::render_cell(&ncer.bank, c, &gfx))
                .map(|r| r.missing_chars)
                .sum();
            if best.as_ref().is_none_or(|b| missing < b.1) {
                best = Some((g, missing, cf));
            }
        }
        let Some((g, missing, cf)) = best else {
            continue;
        };
        let gfx = Graphics {
            chars: cf.characters(),
            palette: pal.palette(),
        };
        let name: String = item
            .path
            .trim_start_matches('/')
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let dir = out.join(&name);
        std::fs::create_dir_all(dir.join("cells")).unwrap();
        std::fs::write(
            dir.join("ncer.json"),
            serde_json::to_string_pretty(&nds_g2d_cell::json::ncer_json(&ncer)).unwrap(),
        )
        .unwrap();
        let mut cells_written = 0;
        for c in 0..ncer.bank.cells.len().min(64) {
            if let Some(r) = render::render_cell(&ncer.bank, c, &gfx) {
                if let Some(png) = render::to_png(&r.image) {
                    std::fs::write(dir.join(format!("cells/cell_{c:04}.png")), png).unwrap();
                    cells_written += 1;
                }
            }
        }
        // Cell animation: same stem, else the next NANR in the group.
        let nanr = pick("NANR")
            .into_iter()
            .find(|&j| stem(&items[j].path) == stem(&item.path))
            .or_else(|| {
                group
                    .iter()
                    .copied()
                    .find(|&j| j > k && sig(&items[j]).as_deref() == Some("NANR"))
            });
        let mut frames_written = 0;
        let mut nanr_path = None;
        if let Some(a) = nanr {
            if let Ok(anim) = nds_g2d_cell::parse_nanr(&items[a].data) {
                nanr_path = Some(items[a].path.clone());
                std::fs::create_dir_all(dir.join("anim")).unwrap();
                std::fs::write(
                    dir.join("nanr.json"),
                    serde_json::to_string_pretty(&nds_g2d_cell::json::nanr_json(&anim)).unwrap(),
                )
                .unwrap();
                for (si, seq) in anim.bank.sequences.iter().enumerate().take(16) {
                    let Some(ext) = render::sequence_extent(&ncer.bank, seq) else {
                        continue;
                    };
                    for fi in 0..seq.frames.len().min(24) {
                        if let Some(r) = render::render_anim_frame(&ncer.bank, seq, fi, ext, &gfx) {
                            if let Some(png) = render::to_png(&r.image) {
                                std::fs::write(
                                    dir.join(format!("anim/seq{si:03}_f{fi:03}.png")),
                                    png,
                                )
                                .unwrap();
                                frames_written += 1;
                            }
                        }
                    }
                }
            }
        }
        let pairing = serde_json::json!({
            "ncer": item.path, "ncgr": items[g].path, "nclr": items[pl].path,
            "nanr": nanr_path, "missing_chars": missing,
            "cells_written": cells_written, "frames_written": frames_written,
        });
        std::fs::write(
            dir.join("pairing.json"),
            serde_json::to_string_pretty(&pairing).unwrap(),
        )
        .unwrap();
        println!(
            "{}: {} cells, {} frames, missing chars {}",
            item.path, cells_written, frames_written, missing
        );
        done += 1;
    }
}
