//! Engine formats without a NITRO-System header: `nds-objstream` (AOBJ sprite
//! animations, TBLS tile banks, BMP bitmaps), `nds-sad` (`sadl` stream audio),
//! `nds-texobj` (TextureObject / TexturePack / TextureData) and `nds-enginetext`
//! (`<INFO>` tag records, converter label headers, comment-led scripts, keyword
//! manifests).

use formatkit_core::Image;
use serde_json::json;

use super::decode::{ex, file, json_file, png, verify, Ctx, Outcome};
use ndskit::enginetext::{self as etext, CommentText, LabelDefs, Manifest, TagInfo};
use ndskit::g3d::tex::{decode_texture, TexParams};
use ndskit::objstream::{self, Object};
use ndskit::sad::Sad;
use ndskit::texobj::{TexFile, TextureObject};

/// The first engine decoder that recognizes `data`.
pub fn engine(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    objstream(ctx, i, data)
        .or_else(|| sad(ctx, i, data))
        .or_else(|| texobj(ctx, i, data))
        .or_else(|| enginetext(ctx, i, data))
}

/// UTF-8 copy of a text file in its detected code page (the lossless escaped form).
fn utf8_copy(ctx: &Ctx, out: &mut Outcome, i: usize, data: &[u8]) -> &'static str {
    let (enc, text) = etext::decode_bytes(data);
    file(ctx, out, ex(&ctx.objs[i], ".utf8.txt"), text.as_bytes());
    enc
}

/// `<INFO>` records, converter label headers, comment-led text, and (for files the
/// walker signs `Text`) keyword manifests.
pub fn enginetext(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    let o = &ctx.objs[i];
    let kind = etext::probe(data).or_else(|| {
        (o.sig == "Text" && etext::manifest::probe(data)).then_some(etext::Kind::Manifest)
    })?;
    let mut out = Outcome::new("nds-enginetext");
    out.info = json!({"kind": kind.name()});
    match kind {
        etext::Kind::TagInfo => match TagInfo::parse(data) {
            Ok(t) => {
                verify(&mut out, ctx, data, Ok(t.to_bytes()));
                let payloads = t.payloads();
                out.info["records"] = json!(t.records.len());
                out.info["payloads"] = json!(payloads.len());
                json_file(ctx, &mut out, ex(o, ".json"), &t.to_json());
                for (n, p) in payloads.iter().enumerate() {
                    let name = p
                        .filename
                        .map(|f| String::from_utf8_lossy(f).replace(['/', '\\'], "_"))
                        .unwrap_or_else(|| "data.bin".into());
                    file(
                        ctx,
                        &mut out,
                        ex(o, &format!(".payload/{n:04}_{name}")),
                        p.data,
                    );
                }
            }
            Err(e) => out.errors.push(format!("<INFO>: {e}")),
        },
        etext::Kind::LabelDefs => match LabelDefs::parse(data) {
            Ok(l) => {
                verify(&mut out, ctx, data, Ok(l.to_bytes()));
                out.info["labels"] = json!(l.labels.len());
                json_file(ctx, &mut out, ex(o, ".json"), &l.to_json());
                out.info["encoding"] = json!(utf8_copy(ctx, &mut out, i, data));
            }
            Err(e) => out.errors.push(format!("label header: {e}")),
        },
        etext::Kind::CommentText => match CommentText::parse(data) {
            Ok(t) => {
                verify(&mut out, ctx, data, Ok(t.to_bytes()));
                let calls = t.calls();
                out.info["lines"] = json!(t.lines.len());
                out.info["calls"] = json!(calls.len());
                if !calls.is_empty() {
                    json_file(ctx, &mut out, ex(o, ".json"), &t.to_json());
                }
                out.info["encoding"] = json!(utf8_copy(ctx, &mut out, i, data));
            }
            Err(e) => out.errors.push(format!("comment text: {e}")),
        },
        etext::Kind::Manifest => match Manifest::parse(data) {
            Ok(m) => {
                verify(&mut out, ctx, data, Ok(m.to_bytes()));
                out.info["statements"] = json!(m.statements().len());
                json_file(ctx, &mut out, ex(o, ".json"), &m.to_json());
            }
            // Not a manifest after all: leave it to the text decoder.
            Err(_) => return None,
        },
    }
    Some(out)
}

/// `sadl` stream audio: header JSON, WAV for the IMA-ADPCM codecs.
pub fn sad(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    if !ndskit::sad::probe(data) {
        return None;
    }
    let mut out = Outcome::new("nds-sad");
    let o = &ctx.objs[i];
    let s = match Sad::parse(data) {
        Ok(s) => s,
        Err(e) => {
            out.errors.push(format!("sadl: {e}"));
            return Some(out);
        }
    };
    verify(&mut out, ctx, data, Ok(s.to_bytes()));
    out.info = json!({"codec": s.codec_name(), "channels": s.channels(), "decoded": s.decodable()});
    json_file(ctx, &mut out, ex(o, ".json"), &s.to_json());
    match s.to_wav() {
        Some(Ok(w)) => file(ctx, &mut out, ex(o, ".wav"), &w),
        Some(Err(e)) => out.errors.push(format!("WAV: {e}")),
        None => {}
    }
    Some(out)
}

/// TextureObject / TexturePack / TextureData: JSON and one PNG per texture.
pub fn texobj(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    if !ndskit::texobj::probe(data) {
        return None;
    }
    let mut out = Outcome::new("nds-texobj");
    let o = &ctx.objs[i];
    let t = match TexFile::parse(data) {
        Ok(t) => t,
        Err(e) => {
            out.errors.push(format!("texture object: {e}"));
            return Some(out);
        }
    };
    verify(&mut out, ctx, data, Ok(t.to_bytes()));
    let objs = t.objects();
    out.info = json!({"class": t.to_json()["class"], "textures": objs.len()});
    json_file(ctx, &mut out, ex(o, ".json"), &t.to_json());
    for (n, x) in objs.iter().enumerate() {
        let suffix = if objs.len() == 1 && matches!(t, TexFile::Object(_)) {
            ".png".to_string()
        } else {
            format!(".{n:03}.png")
        };
        match texture_image(x) {
            Ok(img) => png(ctx, &mut out, ex(o, &suffix), &img),
            Err(e) => out.errors.push(format!("texture {n}: {e}")),
        }
    }
    Some(out)
}

/// Render one TextureObject through the GX texture decoder (rows past the stored ones
/// are left out).
fn texture_image(x: &TextureObject) -> Result<Image, String> {
    if x.format == 5 {
        return Err("4x4-compressed textures carry no palette index data here".into());
    }
    let p = TexParams {
        tex_image_param: (x.format << 26) | (x.t_size << 23) | (x.s_size << 20),
        extra_param: 0,
    };
    let mut texels = x.texels.clone();
    texels.resize(p.data_size(), 0);
    let pal = x.palette.clone().unwrap_or_default();
    let d = decode_texture(p, &texels, &[], &[], &pal, (x.format != 7).then_some(0))
        .map_err(|e| e.to_string())?;
    let (w, rows) = (x.width(), x.rows());
    let mut img = d.image;
    img.rgba.truncate(w * rows * 4);
    img.height = rows as u32;
    Ok(img)
}

/// An AOBJ / TBLS / BMP object: typed JSON, the decoded data, and a rewrite check.
pub fn objstream(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    objstream::probe(data)?;
    let mut out = Outcome::new("nds-objstream");
    let o = &ctx.objs[i];
    let obj = match Object::parse(data) {
        Ok(Some(obj)) => obj,
        Ok(None) => return None,
        Err(e) => {
            out.errors
                .push(format!("{}: {e}", objstream::probe(data)?.name()));
            return Some(out);
        }
    };
    verify(&mut out, ctx, data, Ok(obj.to_bytes()));
    let v = obj.to_json();
    out.info = json!({"class": obj.kind().name(), "revision": v["revision"]});
    json_file(ctx, &mut out, ex(o, ".json"), &v);
    match &obj {
        Object::Aobj(a) => {
            out.info["animations"] = json!(a.animations.len());
            out.info["frames"] = json!(a.frame_count());
        }
        Object::Tbls(t) => match t.tile_data() {
            Ok(d) => file(ctx, &mut out, ex(o, ".tiles.bin"), &d),
            Err(e) => out.errors.push(format!("TBLS data: {e}")),
        },
        Object::Bmp(b) => match b.pixels() {
            Ok(px) => {
                file(ctx, &mut out, ex(o, ".pixels.bin"), &px);
                if let Some((w, h)) = b.size {
                    let (w, h) = (w.max(0) as usize, h.max(0) as usize);
                    if w * h > 0 && w * h == px.len() {
                        let (colors, pal) = palette(ctx, i, &b.palette);
                        out.pairing = json!({"palette": pal, "how": "name in file"});
                        png(ctx, &mut out, ex(o, ".png"), &indexed(&px, w, h, &colors));
                    }
                }
            }
            Err(e) => out.errors.push(format!("BMP pixels: {e}")),
        },
    }
    Some(out)
}

/// The colors of the palette file a bitmap names (`PLTT`, stored `TTLP`: a `u32` byte
/// count and that many bytes of BGR555), or a grey ramp when it is not found.
fn palette(ctx: &Ctx, i: usize, name: &[u8]) -> (Vec<u16>, Option<String>) {
    let want = format!("/{}", String::from_utf8_lossy(name).replace('\\', "/"));
    let found = ctx
        .objs
        .iter()
        .enumerate()
        .find(|(j, p)| *j != i && p.path.eq_ignore_ascii_case(&want))
        .and_then(|(j, p)| {
            let d = ctx.bytes(j);
            let n = u32::from_le_bytes(d.get(4..8)?.try_into().ok()?) as usize;
            (d.starts_with(b"TTLP") && d.len() == 8 + n && n.is_multiple_of(2)).then(|| {
                let c = d[8..]
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect::<Vec<_>>();
                (c, p.path.clone())
            })
        });
    match found {
        Some((c, p)) => (c, Some(p)),
        None => (
            (0..256u16)
                .map(|k| {
                    let v = k * 31 / 255;
                    v | v << 5 | v << 10
                })
                .collect(),
            None,
        ),
    }
}

fn indexed(px: &[u8], w: usize, h: usize, colors: &[u16]) -> Image {
    let mut rgba = Vec::with_capacity(w * h * 4);
    for &p in px {
        let c = colors.get(p as usize).copied().unwrap_or(0);
        let x = |s: u16| (((c >> s) & 31) as u32 * 255 / 31) as u8;
        rgba.extend_from_slice(&[x(0), x(5), x(10), if p == 0 { 0 } else { 255 }]);
    }
    Image {
        width: w as u32,
        height: h as u32,
        rgba,
    }
}
