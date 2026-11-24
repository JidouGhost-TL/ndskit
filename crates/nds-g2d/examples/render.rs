//! Write sample renders from a corpus tree: palette swatches, character sheets and
//! composed screens.
//!
//! Usage: `render <corpus_dir> <out_dir> [max_titles]`
//!
//! Within a title, a screen is paired with the nearest-named character file that is
//! large enough and has the right depth, and the nearest-named palette with enough
//! colors (files from one NARC sit next to each other).
use std::path::{Path, PathBuf};

use nds_g2d::*;

fn list(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn stem_num(p: &Path) -> i64 {
    let s = p.file_stem().unwrap().to_string_lossy();
    let mut parts = s.split('_').map(|x| x.parse::<i64>().unwrap_or(0));
    let a = parts.next().unwrap_or(0);
    let b = parts.next().unwrap_or(0);
    a * 100_000 + b
}

fn write_png(path: &Path, img: &Image) {
    std::fs::write(path, to_png(img).unwrap()).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let root = PathBuf::from(&args[1]);
    let out = PathBuf::from(&args[2]);
    let max_titles: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(30);
    std::fs::create_dir_all(&out).unwrap();
    let mut done = 0;
    let mut summary = Vec::new();
    let stride: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(1);
    for title_dir in list(&root.join("NSCR")).into_iter().step_by(stride.max(1)) {
        if done >= max_titles {
            break;
        }
        let title = title_dir
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let load = |sig: &str| -> Vec<(i64, PathBuf, G2dFile)> {
            list(&root.join(sig).join(&title))
                .into_iter()
                .filter_map(|p| {
                    let f = G2dFile::parse(&std::fs::read(&p).ok()?).ok()?;
                    Some((stem_num(&p), p, f))
                })
                .collect()
        };
        let chars = load("NCGR");
        let pals = load("NCLR");
        if chars.is_empty() || pals.is_empty() {
            continue;
        }
        let mut rendered = 0;
        for (n, sp, sf) in load("NSCR") {
            if rendered >= 2 {
                break;
            }
            let G2dFile::Screen(sf) = sf else { continue };
            let s = sf.screen();
            let max_name = s.entries().iter().map(|e| e.char_name).max().unwrap_or(0) as usize;
            let want_bpp = match (s.format, s.color_mode) {
                (ScreenFormat::Text, ColorMode::Color16x16) => Bpp::Four,
                _ => Bpp::Eight,
            };
            let Some((_, cp, cf)) = chars
                .iter()
                .filter(|(_, _, f)| match f {
                    G2dFile::Character(c) => {
                        let d = c.characters();
                        d.bpp() == want_bpp
                            && d.layout() == CharacterLayout::Character
                            && d.char_count() > max_name
                    }
                    _ => false,
                })
                .min_by_key(|(m, _, _)| (m - n).abs())
            else {
                continue;
            };
            let G2dFile::Character(cf) = cf else { continue };
            let max_pal = s.entries().iter().map(|e| e.palette).max().unwrap_or(0) as usize;
            let need = match s.color_mode {
                ColorMode::Color16x16 => (max_pal + 1) * 16,
                ColorMode::Color256x1 => 256,
                ColorMode::Color256x16 => (max_pal + 1) * 256,
            };
            let Some((_, pp, pf)) = pals
                .iter()
                .filter(|(_, _, f)| match f {
                    G2dFile::Palette(p) => p.expanded_colors().len() >= need.min(256),
                    _ => false,
                })
                .min_by_key(|(m, _, _)| (m - n).abs())
            else {
                continue;
            };
            let G2dFile::Palette(pf) = pf else { continue };
            let colors = pf.expanded_colors();
            // G2D_LAYOUT=linear|blocks forces the entry order of wide screens.
            let layout = match std::env::var("G2D_LAYOUT").as_deref() {
                Ok("linear") => ScreenLayout::Linear,
                Ok("blocks") => ScreenLayout::Blocks,
                _ => s.layout(),
            };
            let r = render_screen_with_layout(
                s,
                Some(cf.characters()),
                &colors,
                PaletteOptions::default(),
                layout,
            )
            .unwrap();
            let name = |p: &Path| p.file_stem().unwrap().to_string_lossy().into_owned();
            let base = format!("{title}__{}", name(&sp));
            write_png(&out.join(format!("{base}_screen.png")), &r.image);
            let sheet = render_character_sheet(
                cf.characters(),
                &colors,
                SheetOptions {
                    colors: PaletteOptions {
                        transparent_zero: false,
                    },
                    ..Default::default()
                },
            )
            .unwrap();
            write_png(
                &out.join(format!("{base}_chars_{}.png", name(cp))),
                &sheet.image,
            );
            write_png(
                &out.join(format!("{base}_palette_{}.png", name(pp))),
                &render_palette(pf.palette(), 8).unwrap(),
            );
            summary.push(format!(
                "{base}: {:?} {:?} {:?} {}x{} chars={} pal={} missing_chars={} missing_colors={}",
                s.format,
                layout,
                s.color_mode,
                s.width,
                s.height,
                name(cp),
                name(pp),
                r.missing_chars,
                r.missing_colors
            ));
            rendered += 1;
        }
        if rendered > 0 {
            done += 1;
        }
    }
    // Bitmap-layout (NCBR-style) character data, rendered with a nearby palette.
    let mut bmp = 0;
    for title_dir in list(&root.join("NCGR")) {
        if bmp >= 6 {
            break;
        }
        let title = title_dir
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let pals: Vec<_> = list(&root.join("NCLR").join(&title))
            .into_iter()
            .filter_map(|p| match G2dFile::parse(&std::fs::read(&p).ok()?).ok()? {
                G2dFile::Palette(f) => Some((stem_num(&p), f)),
                _ => None,
            })
            .collect();
        for p in list(&title_dir) {
            let Ok(G2dFile::Character(c)) = G2dFile::parse(&std::fs::read(&p).unwrap()) else {
                continue;
            };
            let d = c.characters();
            if d.layout() != CharacterLayout::Bitmap || d.size_in_chars().is_none() {
                continue;
            }
            let n = stem_num(&p);
            let Some((_, pf)) = pals.iter().min_by_key(|(m, _)| (m - n).abs()) else {
                continue;
            };
            let sheet = render_character_sheet(
                d,
                &pf.expanded_colors(),
                SheetOptions {
                    colors: PaletteOptions {
                        transparent_zero: false,
                    },
                    ..Default::default()
                },
            )
            .unwrap();
            let base = format!(
                "{title}__{}_bitmap",
                p.file_stem().unwrap().to_string_lossy()
            );
            write_png(&out.join(format!("{base}.png")), &sheet.image);
            summary.push(format!(
                "{base}: {:?} {}x{} chars",
                d.bpp(),
                d.width,
                d.height
            ));
            bmp += 1;
            break;
        }
    }
    std::fs::write(out.join("renders.txt"), summary.join("\n") + "\n").unwrap();
    println!("{}", summary.join("\n"));
}
