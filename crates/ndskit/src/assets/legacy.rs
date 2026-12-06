//! Decoders for `nds-g2d-legacy` (NITRO-CHARACTER files, ntexconv NBF/NTF sets, other
//! NITRO-framed files) and `nds-media` (middleware audio/video containers).

use serde_json::{json, Value};

use super::decode::{ex, file, json_file, png, verify, Ctx, Outcome};
use super::pair::{self, stem, Pick};
use ndskit::g2d::{self, PaletteOptions};
use ndskit::g2d_legacy::{
    self as legacy, json::nc_to_json, render as lrender, NbfSet, NcFile, NcKind, NtfSet,
    RawCharacters, RawPalette, RawPaletteIndex, RawScreen, RawTexels,
};
use ndskit::media::Media;

/// NITRO-CHARACTER signatures.
pub const NC_SIGS: [&str; 5] = ["NCCG", "NCCL", "NCSC", "NCOB", "NCMC"];

/// Parse strictly, then in the stripped form ([`NcFile::parse_lenient`]); the strict
/// error is reported when neither reading succeeds.
fn parse_nc(data: &[u8]) -> Result<NcFile, g2d::G2dError> {
    NcFile::parse(data).or_else(|e| NcFile::parse_lenient(data).map_err(|_| e))
}

/// The base name a `LINK` block points at.
fn link_stem(f: &NcFile) -> Option<String> {
    let t = f.link()?.as_lossy_str();
    let b = t.rsplit(['/', '\\']).next()?.to_string();
    Some(stem(&b))
}

/// The NITRO-CHARACTER file `f` links to (`LINK` name first, then the usual ranking).
fn linked(ctx: &Ctx, i: usize, f: &NcFile, sig: &str) -> Option<(NcFile, Pick)> {
    if let Some(want) = link_stem(f) {
        for &j in ctx.group_of(i) {
            let o = &ctx.objs[j];
            if o.sig == sig && stem(&o.name) == want {
                if let Ok(g) = parse_nc(ctx.bytes(j)) {
                    return Some((
                        g,
                        Pick {
                            idx: j,
                            how: "basename",
                        },
                    ));
                }
            }
        }
    }
    pair::rank(ctx, i, &[sig])
        .into_iter()
        .find_map(|p| parse_nc(ctx.bytes(p.idx)).ok().map(|g| (g, p)))
}

fn colors_of(ctx: &Ctx, i: usize, ncg: &NcFile) -> (Vec<u16>, Option<Pick>) {
    match linked(ctx, i, ncg, "NCCL") {
        Some((l, p)) => match l.palette() {
            Some(pal) => (pal.colors.clone(), Some(p)),
            None => (lrender::gray_ramp(g2d::Bpp::Eight), None),
        },
        None => (lrender::gray_ramp(g2d::Bpp::Eight), None),
    }
}

pub fn nc(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-g2d-legacy");
    let o = &ctx.objs[i];
    let f = match parse_nc(data) {
        Ok(f) => f,
        Err(e) => {
            out.errors.push(format!("{}: {e}", o.sig));
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(f.to_bytes()));
    let missing = f.missing_required();
    let mut variants = Vec::new();
    if !missing.is_empty() {
        variants.push("stripped");
    }
    if f.frame.declared_file_size.is_some() {
        variants.push("cut");
    }
    if !variants.is_empty() {
        out.info = json!({"framing_variants": variants, "missing_blocks": missing});
    }
    json_file(ctx, &mut out, ex(o, ".json"), &nc_to_json(&f));
    let opts = PaletteOptions::default();
    match f.kind {
        NcKind::Palette => {
            if let Some(p) = f.palette() {
                match g2d::palette_swatch(&p.colors, 8) {
                    Ok(img) => png(ctx, &mut out, ex(o, ".palette.png"), &img),
                    Err(e) => out.errors.push(format!("swatch: {e}")),
                }
            }
        }
        NcKind::Character => {
            let (colors, pp) = colors_of(ctx, i, &f);
            out.pairing = json!({"palette": pp.map(|p| p.json(ctx)),
                                 "confidence": pp.map_or("none", |p| p.confidence())});
            match lrender::render_ncg(&f, &colors, opts) {
                Ok(r) => png(ctx, &mut out, ex(o, ".sheet.png"), &r.image),
                Err(e) => out.errors.push(format!("sheet: {e}")),
            }
        }
        NcKind::Screen => {
            let Some((g, gp)) = linked(ctx, i, &f, "NCCG") else {
                out.pairing = json!({"characters": null, "confidence": "none"});
                return out;
            };
            let (colors, pp) = colors_of(ctx, gp.idx, &g);
            out.pairing = json!({
                "characters": gp.json(ctx), "palette": pp.map(|p| p.json(ctx)),
                "confidence": pair::combine(&[Some(gp.confidence()), pp.map(|p| p.confidence())]),
            });
            match lrender::render_nsc(&f, &g, &colors, opts) {
                Ok(r) => png(ctx, &mut out, ex(o, ".screen.png"), &r.image),
                Err(e) => out.errors.push(format!("screen: {e}")),
            }
        }
        NcKind::Cell => {
            let g = linked(ctx, i, &f, "NCCG");
            let one_d = f.mode().is_some_and(|m| m.mapping.is_1d());
            let (colors, pp) = match &g {
                Some((g, gp)) => colors_of(ctx, gp.idx, g),
                None => (lrender::gray_ramp(g2d::Bpp::Eight), None),
            };
            out.pairing = json!({
                "characters": g.as_ref().map(|(_, p)| p.json(ctx)),
                "palette": pp.map(|p| p.json(ctx)),
                "confidence": pair::combine(&[g.as_ref().map(|(_, p)| p.confidence()).or(one_d.then_some("high")),
                                              pp.map(|p| p.confidence())]),
            });
            if !one_d && g.is_none() {
                return out;
            }
            let n = f.cells().map_or(0, |c| c.cells.len());
            let rendered: Vec<(usize, g2d::Rendered)> = (0..n)
                .filter_map(|k| {
                    lrender::render_cell(&f, k, g.as_ref().map(|x| &x.0), &colors, opts)
                        .ok()
                        .map(|r| (k, r))
                })
                .collect();
            let imgs: Vec<&formatkit_core::Image> =
                rendered.iter().map(|(_, r)| &r.image).collect();
            if let Some((a, pos)) = super::decode::atlas(&imgs, 1024, 2) {
                png(ctx, &mut out, ex(o, ".cells.png"), &a);
                let index: Vec<Value> = rendered
                    .iter()
                    .zip(&pos)
                    .map(|((k, r), (x, y))| json!({"cell": k, "x": x, "y": y, "w": r.image.width, "h": r.image.height}))
                    .collect();
                json_file(
                    ctx,
                    &mut out,
                    ex(o, ".cells.json"),
                    &json!({"atlas": ex(o, ".cells.png"), "cells": index}),
                );
            }
        }
        NcKind::MultiCell => {}
    }
    out
}

/// Members of `i`'s group with the same base name and one of `exts`.
fn set_member(ctx: &Ctx, i: usize, ext: &str) -> Option<usize> {
    let me = stem(&ctx.objs[i].name);
    if ctx.objs[i].ext == ext {
        return Some(i);
    }
    ctx.group_of(i)
        .iter()
        .copied()
        .find(|&j| ctx.objs[j].ext == ext && stem(&ctx.objs[j].name) == me)
}

/// `.nbfp`/`.nbfc`/`.nbfs`: each file verifies itself; the screen (or, without one, the
/// characters) renders its set with the crate's inferred shape.
pub fn nbf(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-g2d-legacy");
    let o = &ctx.objs[i];
    let p = set_member(ctx, i, "nbfp");
    let c = set_member(ctx, i, "nbfc");
    let s = set_member(ctx, i, "nbfs");
    let bytes = |j: Option<usize>| j.map(|j| ctx.bytes(j));
    let (set, prefixed) = NbfSet::from_files(bytes(p), bytes(c), bytes(s));
    let own = match o.ext.as_str() {
        "nbfp" => set.palette.as_ref().map(|p| p.to_bytes()),
        "nbfc" => set.characters.as_ref().map(|p| p.to_bytes()),
        _ => set.screen.as_ref().map(|p| p.to_bytes()),
    };
    match own {
        Some(b) => verify(&mut out, ctx, data, Ok(b)),
        None => {
            // Report the plain reading's error.
            let e = match o.ext.as_str() {
                "nbfp" => RawPalette::parse(data).err(),
                "nbfc" => RawCharacters::parse(data).err(),
                _ => RawScreen::parse(data).err(),
            };
            let e = e.map_or("not readable with its set".to_string(), |e| e.to_string());
            out.errors.push(format!("{}: {e}", o.ext));
            return out;
        }
    }
    if prefixed {
        out.info = json!({"variant": "size-prefixed"});
    }
    if o.ext == "nbfp" {
        if let Some(pal) = &set.palette {
            if let Ok(img) = g2d::palette_swatch(&pal.colors, 8) {
                png(ctx, &mut out, ex(o, ".palette.png"), &img);
            }
        }
        // The set renders from its screen or characters.
        if set.screen.is_some() || set.characters.is_some() {
            return out;
        }
    }
    if o.ext == "nbfc" && set.screen.is_some() {
        return out;
    }
    let part = |j: Option<usize>| j.map(|j| ctx.objs[j].path.clone());
    match set.infer() {
        Ok(shape) => {
            out.info = json!({"kind": shape.kind.name(), "bpp": if shape.bpp == g2d::Bpp::Four { 4 } else { 8 },
                              "width": shape.width, "height": shape.height, "inference": shape.notes});
            if prefixed {
                out.info["variant"] = json!("size-prefixed");
            }
            out.pairing = json!({"set": {"nbfp": part(p), "nbfc": part(c), "nbfs": part(s)},
                                 "how": "basename", "confidence": "medium",
                                 "note": "shape inferred: NBF files record neither format nor size"});
            if shape.kind == legacy::NbfKind::ScreenOnly {
                // A text screen whose characters are not in the set: nothing to draw.
                out.pairing["confidence"] = json!("none");
                return out;
            }
            match set.render(&shape) {
                Ok(r) => png(ctx, &mut out, ex(o, ".png"), &r.image),
                Err(e) => out.errors.push(format!("render: {e}")),
            }
        }
        Err(e) if o.ext == "nbfp" => out.info = json!({"set": e.to_string()}),
        Err(e) => out.errors.push(format!("infer: {e}")),
    }
    out
}

/// `.ntft` (with `.ntfp`/`.ntfi` of the same base name) renders the texture; the
/// palette and index files only verify.
pub fn ntf(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-g2d-legacy");
    let o = &ctx.objs[i];
    let own = match o.ext.as_str() {
        "ntft" => RawTexels::parse(data).map(|p| p.to_bytes()),
        "ntfi" => RawPaletteIndex::parse(data).map(|p| p.to_bytes()),
        _ => Ok(data.to_vec()),
    };
    match own {
        Ok(b) => verify(&mut out, ctx, data, Ok(b)),
        Err(e) => {
            out.errors.push(format!("{}: {e}", o.ext));
            return out;
        }
    }
    if o.ext != "ntft" {
        return out;
    }
    let p = set_member(ctx, i, "ntfp");
    let x = set_member(ctx, i, "ntfi");
    let set = NtfSet {
        texels: RawTexels::parse(data).ok(),
        palette: p.map(|j| ctx.bytes(j).to_vec()),
        index: x.and_then(|j| RawPaletteIndex::parse(ctx.bytes(j)).ok()),
    };
    match set.infer() {
        Ok(shape) => {
            out.info = json!({"format": shape.format.name(), "width": shape.width,
                              "height": shape.height, "inference": shape.notes});
            out.pairing = json!({"set": {"ntfp": p.map(|j| ctx.objs[j].path.clone()),
                                         "ntfi": x.map(|j| ctx.objs[j].path.clone())},
                                 "how": "basename", "confidence": "medium",
                                 "note": "shape inferred: NTF files record neither format nor size"});
            match set.render(&shape) {
                Ok(img) => png(ctx, &mut out, ex(o, ".png"), &img),
                Err(e) => out.errors.push(format!("render: {e}")),
            }
        }
        // The texels verified; only the picture is out of reach. NTF files record
        // neither format nor size, and a texel run shorter than the smallest hardware
        // texture (8x8) in the inferred format is a `-nal` image under 8x8 or a part the
        // program sizes itself: nothing to draw without the program's dimensions.
        Err(e) => {
            out.info = json!({"shape": Value::Null, "inference": e.to_string()});
            out.pairing = json!({"set": {"ntfp": p.map(|j| ctx.objs[j].path.clone()),
                                         "ntfi": x.map(|j| ctx.objs[j].path.clone())},
                                 "how": "basename", "confidence": "none",
                                 "note": "texels verified; no shape inferable (under 8x8 in the inferred format)"});
        }
    }
    out
}

/// A NITRO-framed file whose `fileSize` exceeds the data but whose whole blocks end
/// exactly at the end ([`legacy::FramedFile::is_cut`]), with an alphanumeric signature
/// like [`ndskit::nitro::looks_like_nitro`] requires.
pub fn is_cut_framed(data: &[u8]) -> bool {
    legacy::FramedFile::parse(data).is_ok_and(|f| {
        f.is_cut()
            && f.header
                .signature
                .0
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || *c == b' ')
    })
}

/// A NITRO-framed file with no typed layout: exact block model, JSON and verify.
pub fn framed(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    let f = legacy::FramedFile::parse(data).ok()?;
    let mut out = Outcome::new("nds-g2d-legacy");
    out.status = "framed";
    verify(&mut out, ctx, data, Ok(f.to_bytes()));
    json_file(ctx, &mut out, ex(&ctx.objs[i], ".json"), &f.to_json());
    if &f.header.signature.0 == b"NTBG" {
        ntbg(ctx, i, &f, &mut out);
    }
    Some(out)
}

/// An `NTBG` BG screen or OBJ cell grid with its own palette and characters.
fn ntbg(ctx: &Ctx, i: usize, f: &legacy::FramedFile, out: &mut Outcome) {
    let colors = match f
        .block(b"PALT")
        .map(|p| legacy::CountedPalette::parse(&p.payload))
    {
        Some(Ok(p)) => Some(p.colors),
        Some(Err(e)) => {
            out.errors.push(format!("PALT: {e}"));
            return;
        }
        None => None,
    };
    let opts = PaletteOptions::default();
    let rendered = if let Some(b) = f.block(b"BGDT") {
        let bg = match legacy::BgData::parse(&b.payload) {
            Ok(b) => b,
            Err(e) => {
                out.errors.push(format!("BGDT: {e}"));
                return;
            }
        };
        out.info = json!({"block": "BGDT", "width": bg.width, "height": bg.height,
                          "mode": bg.bpp_code, "entry_bytes": bg.entry_bytes});
        let pal = colors.unwrap_or_else(|| lrender::gray_ramp(bg.bpp()));
        lrender::render_bgdt(&bg, &pal, opts)
    } else if let Some(b) = f.block(b"OBJD") {
        let ob = match legacy::ObjData::parse(&b.payload) {
            Ok(b) => b,
            Err(e) => {
                out.errors.push(format!("OBJD: {e}"));
                return;
            }
        };
        out.info = json!({"block": "OBJD", "cols": ob.cols, "rows": ob.rows,
                          "cell": ob.cell_size(), "format": ob.format});
        let pal = colors.unwrap_or_else(|| lrender::gray_ramp(g2d::Bpp::Eight));
        lrender::render_objd(&ob, &pal, opts)
    } else {
        return;
    };
    out.status = "decoded";
    match rendered {
        Ok(r) => {
            if r.missing_colors > 0 {
                // Colors past the file's own palette come from a palette loaded elsewhere.
                out.info["missing_colors"] = json!(r.missing_colors);
            }
            png(ctx, out, ex(&ctx.objs[i], ".png"), &r.image)
        }
        Err(e) => out.errors.push(format!("NTBG render: {e}")),
    }
}

/// Middleware media: metadata JSON, WAV for the standard codecs.
pub fn media(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    let m = match Media::parse(data) {
        Ok(Some(m)) => m,
        Ok(None) => return None,
        // A text file that merely starts like a label file or a Bink signature is left
        // to the text decoder.
        Err(_)
            if matches!(
                ndskit::media::probe(data),
                Some(ndskit::media::Kind::Labels | ndskit::media::Kind::Bink)
            ) && super::text::looks_like_text(data) =>
        {
            return None;
        }
        Err(e) => {
            let mut out = Outcome::new("nds-media");
            out.errors.push(format!("media: {e}"));
            return Some(out);
        }
    };
    let mut out = Outcome::new("nds-media");
    let o = &ctx.objs[i];
    verify(&mut out, ctx, data, Ok(m.to_bytes()));
    out.info = json!({"kind": m.kind().name()});
    json_file(ctx, &mut out, ex(o, ".json"), &m.info());
    match m.to_wav() {
        Some(Ok(w)) => file(ctx, &mut out, ex(o, ".wav"), &w),
        Some(Err(e)) => out.errors.push(format!("WAV: {e}")),
        None => {}
    }
    if ndskit::media::movie::is_movie(data) {
        movie(ctx, &mut out, o, data);
    }
    Some(out)
}

/// Mobiclip / VX movies: the video as `.y4m`, each audio track as `.track<N>.wav`.
fn movie(ctx: &Ctx, out: &mut Outcome, o: &super::walk::Obj, data: &[u8]) {
    use ndskit::media::movie::{decode_movie, track_wav, y4m_header, Y4M_FRAME_TAG};
    if let Some(why) = ndskit::media::movie::unsupported(data) {
        out.info["movie"] = json!(why);
        return;
    }
    if !ctx.sink.enabled() {
        return;
    }
    let rel = ex(o, ".y4m");
    let mut decoded = None;
    let mut fail = None;
    let written = ctx.sink.write_with(&rel, &mut |w| {
        let h = match y4m_header(data) {
            Ok(h) => h,
            Err(e) => {
                fail = Some(e.to_string());
                return Err(std::io::Error::other("movie header"));
            }
        };
        w.write_all(h.as_bytes())?;
        let mut io_err = None;
        let r = decode_movie(data, &mut |f| {
            let r = w.write_all(Y4M_FRAME_TAG).and_then(|()| w.write_all(f));
            r.map_err(|e| {
                let msg = e.to_string();
                io_err = Some(e);
                ndskit::media::MediaError::Invalid(msg)
            })
        });
        match r {
            Ok(d) => {
                decoded = Some(d);
                Ok(())
            }
            Err(e) => {
                if let Some(e) = io_err {
                    return Err(e);
                }
                fail = Some(e.to_string());
                Err(std::io::Error::other("decode failed"))
            }
        }
    });
    match (written, fail) {
        (_, Some(e)) => {
            out.errors.push(format!("movie: {e}"));
            return;
        }
        (Err(e), None) => {
            out.errors.push(format!("write {rel}: {e}"));
            return;
        }
        (Ok(()), None) => out.exports.push(rel),
    }
    let Some(d) = decoded else { return };
    out.status = "decoded";
    out.info["frames"] = json!(d.frames);
    if let Some(f) = d.stopped_at {
        // the retail output is undefined from this frame on (outside the retail clamp table)
        out.info["stopped_at_frame"] = json!(f);
        out.info["stopped_why"] = json!("frame outside the retail clamp table");
    }
    out.info["audio_codec"] = json!(d.audio_codec);
    out.info["audio_tracks"] = json!(d.tracks.len());
    for (t, s) in d.tracks.iter().enumerate() {
        match track_wav(d.audio_rate, s) {
            Ok(w) => file(ctx, out, ex(o, &format!(".track{t}.wav")), &w),
            Err(e) => out.errors.push(format!("track {t}: {e}")),
        }
    }
}
