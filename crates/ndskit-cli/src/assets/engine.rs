//! Decoders for `nds-engine-gfx`: engine-specific image and data files typed from the
//! retail readers, and GIF.

use serde_json::json;

use super::decode::{atlas, ex, png, sheet, verify, Ctx, Outcome};
use ndskit::engine_gfx::gif::Gif;
use ndskit::engine_gfx::nimg::{Nimg, Pixels};
use ndskit::engine_gfx::rgca::Rgca;
use ndskit::g2d::CharacterData;

/// Whether this module decodes an object with signature `sig`.
pub fn claims(sig: &str, data: &[u8]) -> bool {
    match sig {
        "GIF8" => Gif::is_gif(data),
        "NIMG" => true,
        "RGCA" => true,
        _ => false,
    }
}

pub fn decode(ctx: &Ctx, i: usize, data: &[u8], sig: &str) -> Outcome {
    match sig {
        "GIF8" => gif(ctx, i, data),
        "NIMG" => nimg(ctx, i, data),
        "RGCA" => rgca(ctx, i, data),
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
