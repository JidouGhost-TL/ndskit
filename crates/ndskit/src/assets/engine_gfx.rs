//! Decoders for `nds-engine-gfx`: engine-specific image and data files typed from the
//! retail readers, and GIF.

use serde_json::json;

use super::decode::{atlas, ex, file, json_file, png, sheet, verify, Ctx, Outcome};
use super::pair::Pick;
use ndskit::engine_gfx::bldt::{self, Bldt, Body, Kind};
use ndskit::engine_gfx::dst1::Dst1;
use ndskit::engine_gfx::fnt1::Fnt1;
use ndskit::engine_gfx::ftex::Ftex;
use ndskit::engine_gfx::gif::Gif;
use ndskit::engine_gfx::grph::Grph;
use ndskit::engine_gfx::nametex::NameTexture;
use ndskit::engine_gfx::nfid::Nfid;
use ndskit::engine_gfx::ngr1::Ngr1;
use ndskit::engine_gfx::nimg::{Nimg, Pixels};
use ndskit::engine_gfx::ntex::Ntex;
use ndskit::engine_gfx::piff::Piff;
use ndskit::engine_gfx::pscr::{Flap, Rcsp};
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
        "BLDT" => Bldt::parse(data).is_ok(),
        "PIFF" => true,
        "NGR1" => Ngr1::parse(data).is_ok(),
        "FNT1" => Fnt1::parse(data).is_ok(),
        // Every DST1-magic object: a version word no loader accepts is a decode error.
        "DST1" => data.starts_with(b"DST1"),
        "NFID" => Nfid::probe(data),
        "RCSP" => Rcsp::parse(data).is_ok(),
        "FLAP" => Flap::parse(data).is_ok(),
        // Onyx HSEM objects are claimed first (see decode); the rest may be this mesh.
        "HSEM" => ndskit::engine_gfx::colmesh::CollisionMesh::probe(data),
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
        "BLDT" => bldt(ctx, i, data),
        "PIFF" => piff(ctx, i, data),
        "NGR1" => ngr1(ctx, i, data),
        "FNT1" => fnt1(ctx, i, data),
        "DST1" => dst1(ctx, i, data),
        "NFID" => nfid(ctx, i, data),
        "RCSP" | "FLAP" => pscr(ctx, i, data, sig),
        "HSEM" => colmesh(ctx, i, data),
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

fn ngr1(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let f = Ngr1::parse(data).expect("checked by claims");
    verify(&mut out, ctx, data, Ok(f.to_bytes()));
    out.info = json!({"width": f.width, "height": f.height, "mode": f.mode(),
                      "map": !f.map.is_empty(), "colors": f.colors(), "frames": f.frame_count()});
    match f.to_image() {
        Some(img) => png(ctx, &mut out, ex(&ctx.objs[i], ".png"), &img),
        None => out.info["pixels"] = json!(format!("mode {} layout not rendered", f.mode())),
    }
    out
}

fn dst1(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let f = match Dst1::parse(data) {
        Ok(f) => f,
        Err(e) => {
            out.errors.push(format!("DST1: {e}"));
            return out;
        }
    };
    verify(&mut out, ctx, data, f.to_bytes().map_err(|e| e.to_string()));
    out.info = json!({"format": ndskit::engine_gfx::texel::gx_name(f.format as u8), "width": f.width,
                      "height": f.height, "colors": f.colors(),
                      "layout": format!("{:?}", f.layout).to_lowercase()});
    match f.to_image() {
        Ok(img) => png(ctx, &mut out, ex(&ctx.objs[i], ".png"), &img),
        Err(e) => out.errors.push(format!("DST1: {e}")),
    }
    out
}

fn nfid(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let f = match Nfid::parse(data) {
        Ok(f) => f,
        Err(e) => {
            out.errors.push(format!("NFID: {e}"));
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(f.to_bytes()));
    let desc = f.description();
    out.info = json!({"glyphs": f.glyphs.len(), "metric": f.metric, "description": desc.is_some()});
    let glyphs: Vec<_> = f
        .glyphs
        .iter()
        .map(|g| json!({"code": g.code, "values": g.values}))
        .collect();
    json_file(
        ctx,
        &mut out,
        ex(&ctx.objs[i], ".json"),
        &json!({"format": "NFID", "metric": f.metric, "description": desc, "glyphs": glyphs}),
    );
    out
}

fn pscr(ctx: &Ctx, i: usize, data: &[u8], sig: &str) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let img = if sig == "RCSP" {
        let f = Rcsp::parse(data).expect("checked by claims");
        verify(&mut out, ctx, data, f.to_bytes().map_err(|e| e.to_string()));
        out.info = json!({"width": f.width, "height": f.height, "mode": f.mode, "aux": f.aux});
        f.to_image()
    } else {
        let f = Flap::parse(data).expect("checked by claims");
        verify(&mut out, ctx, data, f.to_bytes().map_err(|e| e.to_string()));
        out.info = json!({"width": f.width, "height": f.height, "value": f.value});
        f.to_image()
    };
    png(ctx, &mut out, ex(&ctx.objs[i], ".png"), &img);
    out
}

fn fnt1(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let f = Fnt1::parse(data).expect("checked by claims");
    verify(&mut out, ctx, data, Ok(f.to_bytes()));
    out.info = json!({"width": f.width, "height": f.height(), "glyphs": f.glyphs.len(),
                      "colors": f.colors()});
    let o = &ctx.objs[i];
    png(ctx, &mut out, ex(o, ".png"), &f.to_image());
    let glyphs: Vec<_> = f
        .glyphs
        .iter()
        .map(|g| {
            json!({"code": g.code, "char": g.text(), "x": g.x, "advance": g.advance(),
                        "ink_width": g.ink_width(), "bearing_y": g.bearing_y()})
        })
        .collect();
    json_file(
        ctx,
        &mut out,
        ex(o, ".json"),
        &json!({"format": "FNT1", "width": f.width, "height": f.height(), "glyphs": glyphs}),
    );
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

/// A name-headed texture (`.tx`), whatever its signature: its first bytes are the
/// texture's name, so the row is filed under its own format, `nametex`. `None` unless
/// the bytes parse as one.
pub fn nametex(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    let t = NameTexture::parse(data).ok()?;
    let mut out = Outcome::new("nds-engine-gfx");
    out.format = Some("nametex".into());
    verify(&mut out, ctx, data, t.to_bytes().map_err(|e| e.to_string()));
    out.info = json!({"name": String::from_utf8_lossy(t.name()), "gx_format": t.format_name(),
                      "size": [t.width, t.height]});
    match t.to_image() {
        Ok(img) => png(ctx, &mut out, ex(&ctx.objs[i], ".png"), &img),
        Err(e) => fail(&mut out, "name-headed texture", e),
    }
    Some(out)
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

/// The typed body of BLDT object `j` (kind from its extension).
fn bldt_body(ctx: &Ctx, j: usize) -> Option<Body> {
    let f = Bldt::parse(ctx.bytes(j)).ok()?;
    let (inner, _) = f.inner().ok()?;
    Body::parse(Kind::from_ext(&ctx.objs[j].ext), &inner).ok()
}

/// Same-directory BLDT files of `ext` whose names pass `want`, in name order.
fn bldt_partners(ctx: &Ctx, i: usize, ext: &str, want: impl Fn(&str) -> bool) -> Vec<usize> {
    let mut v: Vec<usize> = ctx
        .group_of(i)
        .iter()
        .copied()
        .filter(|&j| ctx.objs[j].sig == "BLDT" && ctx.objs[j].ext.eq_ignore_ascii_case(ext))
        .filter(|&j| want(&ctx.objs[j].name))
        .collect();
    v.sort_by(|&a, &b| ctx.objs[a].name.cmp(&ctx.objs[b].name));
    v
}

/// The palette of a picture: the first `<stem>_col_*.dscr` (alternates sort after it).
fn bldt_palette(ctx: &Ctx, i: usize) -> Option<(Vec<u16>, Pick)> {
    let st = bldt::stem(&ctx.objs[i].name)?.to_string();
    let pre = format!("{st}_col_");
    bldt_partners(ctx, i, "dscr", |n| n.starts_with(&pre))
        .into_iter()
        .find_map(|j| match bldt_body(ctx, j) {
            Some(Body::Palette(p)) => Some((
                p.colors,
                Pick {
                    idx: j,
                    how: "prefix",
                },
            )),
            _ => None,
        })
}

fn bldt(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let o = &ctx.objs[i];
    let f = match Bldt::parse(data) {
        Ok(f) => f,
        Err(e) => {
            fail(&mut out, "BLDT", e);
            return out;
        }
    };
    let kind = Kind::from_ext(&o.ext);
    let body = match f
        .inner()
        .and_then(|(b, nested)| Ok((Body::parse(kind, &b)?, b, nested)))
    {
        Ok(b) => b,
        Err(e) => {
            fail(&mut out, "BLDT body", e);
            return out;
        }
    };
    let (body, raw, nested) = body;
    let back = (body.to_bytes() == raw)
        .then(|| f.to_bytes())
        .ok_or("body re-encodes differently".to_string());
    verify(&mut out, ctx, data, back);
    out.info = json!({"kind": kind.name(), "compressed": f.stream.is_some(), "nested": nested});
    let pal = bldt_palette(ctx, i);
    let pal_json = |out: &mut Outcome, extra: serde_json::Value| {
        let mut p = json!({"palette": pal.as_ref().map(|p| p.1.json(ctx)),
                           "confidence": pal.as_ref().map_or("none", |p| p.1.confidence())});
        if let (Some(m), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            m.extend(e.clone());
        }
        out.pairing = p;
    };
    match &body {
        Body::Palette(p) => match ndskit::g2d::palette_swatch(&p.colors, 16) {
            Ok(img) => png(ctx, &mut out, ex(o, ".palette.png"), &img),
            Err(e) => fail(&mut out, "swatch", e),
        },
        Body::Characters(c) if c.mode < 4 => {
            pal_json(&mut out, json!({}));
            png(
                ctx,
                &mut out,
                ex(o, ".sheet.png"),
                &c.sheet(pal.as_ref().map(|p| p.0.as_slice())),
            );
        }
        Body::Screen(s) => {
            let st = bldt::stem(&o.name).map(|s| format!("{s}_img_"));
            let cands = st.map_or_else(Vec::new, |pre| {
                bldt_partners(ctx, i, "dsir", |n| n.starts_with(&pre))
            });
            // Of several candidates, the one that leaves the fewest entries unresolved.
            let best = cands
                .iter()
                .filter_map(|&j| match bldt_body(ctx, j) {
                    Some(Body::Characters(c)) if c.mode & 2 == 0 => {
                        let (img, m) = s.render(&c, pal.as_ref().map(|p| p.0.as_slice()));
                        Some((m, j, img))
                    }
                    _ => None,
                })
                .min_by_key(|x| x.0);
            let Some((missing, j, img)) = best else {
                pal_json(&mut out, json!({"characters": null}));
                out.pairing["confidence"] = json!("none");
                return out;
            };
            let cp = Pick {
                idx: j,
                how: if cands.len() == 1 {
                    "prefix"
                } else {
                    "nearest"
                },
            };
            pal_json(&mut out, json!({"characters": cp.json(ctx)}));
            if missing > 0 {
                out.info["missing_chars"] = json!(missing);
            }
            png(ctx, &mut out, ex(o, ".png"), &img);
        }
        Body::Sprites(sp) => {
            let base = o
                .name
                .rsplit_once('.')
                .map_or(o.name.as_str(), |(b, _)| b)
                .to_string();
            let chars = bldt_partners(ctx, i, "dsir", |n| {
                n.rsplit_once('.')
                    .map_or(n, |(b, _)| b)
                    .trim_end_matches("_LZ")
                    == base
            })
            .into_iter()
            .find_map(|j| match bldt_body(ctx, j) {
                Some(Body::Characters(c)) => Some((
                    c,
                    Pick {
                        idx: j,
                        how: "basename",
                    },
                )),
                _ => None,
            });
            out.info["cells"] = json!(sp.cells.len());
            out.info["animations"] = json!(sp.animations.len());
            if sp.frames_past_cells() > 0 {
                out.info["frames_past_cells"] = json!(sp.frames_past_cells());
            }
            let Some((c, cp)) = chars else {
                pal_json(&mut out, json!({"characters": null}));
                out.pairing["confidence"] = json!("none");
                return out;
            };
            pal_json(&mut out, json!({"characters": cp.json(ctx)}));
            let cells: Vec<(usize, formatkit_core::Image, (i32, i32))> = (0..sp.cells.len())
                .filter_map(|k| {
                    sp.render_cell(k, &c, pal.as_ref().map(|p| p.0.as_slice()))
                        .map(|(im, org)| (k, im, org))
                })
                .collect();
            let imgs: Vec<&formatkit_core::Image> = cells.iter().map(|x| &x.1).collect();
            if let Some((a, pos)) = atlas(&imgs, 1024, 2) {
                png(ctx, &mut out, ex(o, ".cells.png"), &a);
                let index: Vec<_> = cells.iter().zip(&pos).map(|((k, im, org), (x, y))| {
                    json!({"cell": k, "x": x, "y": y, "w": im.width, "h": im.height, "origin": [org.0, org.1]})
                }).collect();
                json_file(
                    ctx,
                    &mut out,
                    ex(o, ".cells.json"),
                    &json!({"atlas": ex(o, ".cells.png"), "cells": index}),
                );
            }
        }
        Body::PaletteAnimation(p) => {
            let tracks: Vec<_> = p.tracks.iter().map(|t| json!({"first_color": t.first_color,
                "keys": t.keys.iter().map(|k| json!({"duration": k.duration, "colors": k.colors})).collect::<Vec<_>>()})).collect();
            json_file(ctx, &mut out, ex(o, ".json"), &json!({"tracks": tracks}));
        }
        _ => {}
    }
    out
}

fn piff(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-engine-gfx");
    let o = &ctx.objs[i];
    let f = match Piff::parse(data) {
        Ok(f) => f,
        Err(e) => {
            fail(&mut out, "PIFF", e);
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(f.to_bytes()));
    let l = match f.load() {
        Ok(l) => l,
        Err(e) => {
            fail(&mut out, "PIFF load", e);
            return out;
        }
    };
    out.info = json!({"sections": l.sections.len(), "symbols": l.symbols.len()});
    match l.textures() {
        Ok(t) if !t.is_empty() => {
            let mut index = Vec::new();
            for (k, x) in t.iter().enumerate() {
                match x.to_image() {
                    Ok(img) => {
                        let rel = ex(o, &format!(".tex{k}.png"));
                        index.push(json!({"texture": k, "name": x.name, "file": rel,
                                          "format": x.format, "width": x.width, "height": x.height}));
                        png(ctx, &mut out, rel, &img);
                    }
                    Err(e) => fail(&mut out, "texture", e),
                }
            }
            out.info["textures"] = json!(t.len());
            json_file(
                ctx,
                &mut out,
                ex(o, ".textures.json"),
                &json!({"textures": index}),
            );
        }
        Ok(_) => {}
        Err(e) => fail(&mut out, "TexturePool", e),
    }
    match l.sprite_frames() {
        Some(Ok(frames)) => {
            out.info["sprite_frames"] = json!(frames.len());
            let drawn: Vec<(usize, &formatkit_core::Image)> = frames
                .iter()
                .enumerate()
                .filter_map(|(k, f)| f.as_ref().map(|im| (k, im)))
                .collect();
            let imgs: Vec<&formatkit_core::Image> = drawn.iter().map(|x| x.1).collect();
            if let Some((a, pos)) = atlas(&imgs, 1024, 2) {
                png(ctx, &mut out, ex(o, ".frames.png"), &a);
                let index: Vec<_> = drawn.iter().zip(&pos).map(|((k, im), (x, y))| {
                    json!({"frame": k, "x": x, "y": y, "w": im.width, "h": im.height})
                }).collect();
                json_file(
                    ctx,
                    &mut out,
                    ex(o, ".frames.json"),
                    &json!({"atlas": ex(o, ".frames.png"), "frames": index}),
                );
            }
        }
        Some(Err(e)) => fail(&mut out, "FRAMEPOOL", e),
        None => {}
    }
    out
}

/// Engine `HSEM` triangle mesh: OBJ of the triangles, JSON of the header.
fn colmesh(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    use ndskit::engine_gfx::colmesh::CollisionMesh;
    let mut out = Outcome::new("nds-engine-gfx");
    let o = &ctx.objs[i];
    let m = match CollisionMesh::parse(data) {
        Ok(m) => m,
        Err(e) => {
            out.errors.push(format!("HSEM: {e}"));
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(m.to_bytes()));
    out.info =
        json!({"kind": "collision-mesh", "triangles": m.triangles.len(), "attribute": m.attribute});
    file(ctx, &mut out, ex(o, ".obj"), m.to_obj().as_bytes());
    out
}
