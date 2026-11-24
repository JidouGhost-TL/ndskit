//! Decoders for `nds-engine-gfx`: engine-specific image and data files typed from the
//! retail readers, and GIF.

use serde_json::json;

use super::decode::{atlas, ex, json_file, png, sheet, verify, Ctx, Outcome};
use super::pair::Pick;
use ndskit::engine_gfx::ftex::Ftex;
use ndskit::engine_gfx::gif::Gif;
use ndskit::engine_gfx::grph::Grph;
use ndskit::engine_gfx::nimg::{Nimg, Pixels};
use ndskit::engine_gfx::ntex::Ntex;
use ndskit::engine_gfx::rgca::Rgca;
use ndskit::engine_gfx::vchr::{Vchr, Vpal, Vscr};
use ndskit::g2d::CharacterData;

/// Whether this module decodes an object with signature `sig`.
pub fn claims(sig: &str, data: &[u8]) -> bool {
    match sig {
        "GIF8" => Gif::is_gif(data),
        "NIMG" => true,
        "RGCA" | "NTEX" | "FTEX" | "VCHR" | "VPAL" | "VSCR" => true,
        // A GRPH the typed reader refuses stays with the generic NITRO-framed model.
        "GRPH" => Grph::parse(data).is_ok(),
        _ => false,
    }
}

pub fn decode(ctx: &Ctx, i: usize, data: &[u8], sig: &str) -> Outcome {
    match sig {
        "GIF8" => gif(ctx, i, data),
        "NIMG" => nimg(ctx, i, data),
        "RGCA" => rgca(ctx, i, data),
        "NTEX" => ntex(ctx, i, data),
        "FTEX" => ftex(ctx, i, data),
        "VCHR" | "VPAL" | "VSCR" => vfile(ctx, i, data, sig),
        "GRPH" => grph(ctx, i, data),
        _ => unreachable!("claims() admits only the signatures handled here"),
    }
}

fn gif(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let o = &ctx.objs[i];
    let g = match Gif::parse(data) {
        Ok(g) => g,
        Err(e) => {
            out.errors.push(format!("GIF: {e}"));
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(g.to_bytes()));
    let frames = match g.frames() {
        Ok(f) => f,
        Err(e) => {
            out.errors.push(format!("GIF: {e}"));
            return out;
        }
    };
    out.info = json!({"version": String::from_utf8_lossy(&g.version), "width": g.width,
                      "height": g.height, "frames": frames.len(),
                      "delays": frames.iter().map(|f| f.delay).collect::<Vec<_>>()});
    if let Some(f) = frames.first() {
        png(ctx, &mut out, ex(o, ".png"), &f.image);
    }
    if frames.len() > 1 {
        let imgs: Vec<&formatkit_core::Image> = frames.iter().map(|f| &f.image).collect();
        if let Some((a, _)) = atlas(&imgs, 4096, 0) {
            png(ctx, &mut out, ex(o, ".frames.png"), &a);
        }
    }
    out
}

fn nimg(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let f = match Nimg::parse(data) {
        Ok(f) => f,
        Err(e) => {
            out.errors.push(format!("NIMG: {e}"));
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(f.to_bytes()));
    out.info = json!({"pixel_type": f.pixel_type.name(), "width": f.width, "height": f.height,
                      "compressed": matches!(f.pixels, Pixels::Compressed(_))});
    match f.to_image() {
        Ok(img) => png(ctx, &mut out, ex(&ctx.objs[i], ".png"), &img),
        Err(e) => out.errors.push(format!("NIMG: {e}")),
    }
    out
}

fn parse_rgca(d: &[u8]) -> Result<(Rgca, bool), String> {
    match Rgca::parse(d) {
        Ok(f) => Ok((f, false)),
        Err(e) => Rgca::parse_lenient(d)
            .map(|f| (f, true))
            .map_err(|_| e.to_string()),
    }
}

/// `RGCA` character data for the cell and sheet renderers.
pub fn rgca_chars(d: &[u8]) -> Option<CharacterData> {
    parse_rgca(d).ok().map(|(f, _)| f.characters())
}

fn rgca(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let (f, lenient) = match parse_rgca(data) {
        Ok(f) => f,
        Err(e) => {
            out.errors.push(format!("RGCA: {e}"));
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(f.to_bytes()));
    let chars = f.characters();
    out.info = json!({"bpp": if f.pixel_format == 3 { 4 } else { 8 }, "chars": chars.char_count(),
                      "mapping": f.mapping, "width": f.width, "height": f.height});
    if lenient {
        out.info["framing_variants"] = json!(["cut"]);
    }
    sheet(ctx, &mut out, i, &chars, &["NCLR", "NCPR"]);
    out
}

fn fail(out: &mut Outcome, what: &str, e: impl std::fmt::Display) {
    out.errors.push(format!("{what}: {e}"));
}

fn ntex(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let f = match Ntex::parse(data) {
        Ok(f) => f,
        Err(e) => {
            fail(&mut out, "NTEX", e);
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(f.to_bytes()));
    let o = &ctx.objs[i];
    out.info = json!({"layout": f.layout_name(), "gx_format": f.gx_format(),
                      "colors": f.colors().len()});
    match f.to_image() {
        Ok(Some(img)) => png(ctx, &mut out, ex(o, ".png"), &img),
        Ok(None) => match ndskit::g2d::palette_swatch(&f.colors(), 16) {
            Ok(img) => png(ctx, &mut out, ex(o, ".palette.png"), &img),
            Err(e) => fail(&mut out, "swatch", e),
        },
        Err(e) => fail(&mut out, "NTEX", e),
    }
    out
}

/// The object in `i`'s directory with leaf name `name` (case-insensitive).
fn sibling(ctx: &Ctx, i: usize, name: &str) -> Option<usize> {
    ctx.group_of(i)
        .iter()
        .copied()
        .find(|&j| ctx.objs[j].name.eq_ignore_ascii_case(name))
}

/// The object at filesystem path `p` (from the root, case-insensitive), or `p.lz`.
fn by_path(ctx: &Ctx, p: &[u8]) -> Option<usize> {
    let p = String::from_utf8_lossy(p).replace('\\', "/");
    let p = format!("/{}", p.trim_start_matches('/'));
    let lz = format!("{p}.lz");
    let hit = |q: &str| {
        ctx.objs
            .iter()
            .position(|o| o.parent.is_none() && o.path.eq_ignore_ascii_case(q))
    };
    hit(&p).or_else(|| hit(&lz))
}

fn ftex(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let f = match Ftex::parse(data) {
        Ok(f) => f,
        Err(e) => {
            fail(&mut out, "FTEX", e);
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(f.to_bytes()));
    let o = &ctx.objs[i];
    match &f {
        Ftex::Texture(t) => {
            out.info = json!({"variant": "texture", "codec": format!("{:?}", t.codec()).to_lowercase(),
                              "gx_format": t.format, "width": t.width, "height": t.height});
            let ext = if t.has_palette() {
                None
            } else {
                // The program names the palette of a palette-less texture
                // `<dir>/team<n>.pal`; team 0 is drawn.
                let p = sibling(ctx, i, "team0.pal").map(|j| Pick {
                    idx: j,
                    how: "code-name",
                });
                out.pairing = json!({"palette": p.map(|p| p.json(ctx)),
                                     "confidence": p.map_or("none", |p| p.confidence())});
                p.map(|p| ctx.bytes(p.idx))
            };
            match t.to_image(ext) {
                Ok(img) => png(ctx, &mut out, ex(o, ".png"), &img),
                Err(e) => fail(&mut out, "FTEX", e),
            }
        }
        Ftex::Archive(a) => {
            out.info = json!({"variant": "archive", "members": a.members.len()});
            match a.images() {
                Ok(imgs) => {
                    for (k, img) in imgs.iter().enumerate() {
                        png(ctx, &mut out, ex(o, &format!(".{k}.png")), img);
                    }
                }
                Err(e) => fail(&mut out, "FTEX archive", e),
            }
        }
    }
    out
}

/// `VCHR`, `VPAL`, `VSCR`: characters, palette, screen of one engine; the screen and
/// characters name their partner by path.
fn vfile(ctx: &Ctx, i: usize, data: &[u8], sig: &str) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let o = &ctx.objs[i];
    let pal_of = |c: &Vchr| -> (Option<Vpal>, Option<Pick>) {
        let Some(j) = (!c.palette_path.is_empty())
            .then(|| by_path(ctx, &c.palette_path))
            .flatten()
        else {
            return (None, None);
        };
        (
            Vpal::parse(ctx.bytes(j)).ok(),
            Some(Pick {
                idx: j,
                how: "embedded-path",
            }),
        )
    };
    match sig {
        "VPAL" => match Vpal::parse(data) {
            Ok(p) => {
                verify(&mut out, ctx, data, Ok(p.to_bytes()));
                out.info =
                    json!({"colors_per_palette": p.colors_per_palette, "palettes": p.palettes});
                match ndskit::g2d::palette_swatch(&p.colors, 16) {
                    Ok(img) => png(ctx, &mut out, ex(o, ".palette.png"), &img),
                    Err(e) => fail(&mut out, "swatch", e),
                }
            }
            Err(e) => fail(&mut out, "VPAL", e),
        },
        "VCHR" => match Vchr::parse(data) {
            Ok(c) => {
                verify(&mut out, ctx, data, Ok(c.to_bytes()));
                out.info = json!({"bpp": c.bpp(), "width": c.width, "height": c.height,
                                  "palette_path": String::from_utf8_lossy(&c.palette_path)});
                let (pal, pick) = pal_of(&c);
                out.pairing = json!({"palette": pick.map(|p| p.json(ctx)),
                                     "confidence": if pal.is_some() { "high" } else { "none" }});
                png(ctx, &mut out, ex(o, ".sheet.png"), &c.sheet(pal.as_ref()));
            }
            Err(e) => fail(&mut out, "VCHR", e),
        },
        _ => match Vscr::parse(data) {
            Ok(s) => {
                verify(&mut out, ctx, data, Ok(s.to_bytes()));
                out.info = json!({"width": s.width, "height": s.height,
                                  "characters_path": String::from_utf8_lossy(&s.chars_path)});
                let cj = (!s.chars_path.is_empty())
                    .then(|| by_path(ctx, &s.chars_path))
                    .flatten();
                let Some(chars) = cj.and_then(|j| Vchr::parse(ctx.bytes(j)).ok()) else {
                    out.pairing = json!({"characters": null, "confidence": "none"});
                    return out;
                };
                let cp = Pick {
                    idx: cj.unwrap(),
                    how: "embedded-path",
                };
                let (pal, pp) = pal_of(&chars);
                out.pairing = json!({"characters": cp.json(ctx), "palette": pp.map(|p| p.json(ctx)),
                                     "confidence": if pal.is_some() { "high" } else { "low" }});
                let (img, missing) = s.render(&chars, pal.as_ref());
                if missing > 0 {
                    out.info["missing_chars"] = json!(missing);
                }
                png(ctx, &mut out, ex(o, ".png"), &img);
            }
            Err(e) => fail(&mut out, "VSCR", e),
        },
    }
    out
}

fn grph(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let f = match Grph::parse(data) {
        Ok(f) => f,
        Err(e) => {
            fail(&mut out, "GRPH", e);
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(f.to_bytes()));
    let o = &ctx.objs[i];
    let Some(pal) = f.palette() else {
        return out;
    };
    let mut missing = 0;
    let mut images = Vec::new();
    for (k, g) in f.images().enumerate() {
        match g.render(pal) {
            Ok((img, m)) => {
                missing += m;
                images.push((k, img));
            }
            Err(e) => fail(&mut out, "GIMG", e),
        }
    }
    out.info = json!({"images": images.len(), "palette_colors": pal.colors.len(),
                      "first_index": pal.first_index, "animations": f.animations().map_or(0, |a| a.anims.len())});
    if missing > 0 {
        // The palette block leaves these colors to a palette loaded elsewhere.
        out.info["pixels_outside_palette"] = json!(missing);
    }
    if let [(_, img)] = images.as_slice() {
        png(ctx, &mut out, ex(o, ".png"), img);
    } else if !images.is_empty() {
        let imgs: Vec<&formatkit_core::Image> = images.iter().map(|(_, im)| im).collect();
        if let Some((a, pos)) = atlas(&imgs, 1024, 2) {
            png(ctx, &mut out, ex(o, ".images.png"), &a);
            let index: Vec<_> = images.iter().zip(&pos).map(|((k, im), (x, y))| {
                json!({"image": k, "x": x, "y": y, "w": im.width, "h": im.height})
            }).collect();
            json_file(
                ctx,
                &mut out,
                ex(o, ".images.json"),
                &json!({"atlas": ex(o, ".images.png"), "images": index}),
            );
        }
    }
    if let Some(a) = f.animations() {
        let anims: Vec<_> = a
            .anims
            .iter()
            .map(|x| {
                json!({"id": x.id, "loop": x.looped, "first_image": x.first_image,
            "frames": x.frames.iter().map(|fr| json!({"x": fr.x, "y": fr.y, "w": fr.w, "h": fr.h,
                "duration": fr.duration})).collect::<Vec<_>>()})
            })
            .collect();
        json_file(
            ctx,
            &mut out,
            ex(o, ".anim.json"),
            &json!({"animations": anims}),
        );
    }
    out
}
