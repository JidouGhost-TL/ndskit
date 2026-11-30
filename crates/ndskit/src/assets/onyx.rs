//! Decoders for `nds-onyx`: Onyx engine resource objects and `SE3B` scenes.
//!
//! Objects name each other by ROM path, so textures and meshes resolve their texels,
//! palettes and geometry through a title-wide path index.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::decode::{ex, file, json_file, png, verify, Ctx, Outcome};
use ndskit::g3d::tex::{Decoded, TexFormat};
use ndskit::onyx::{self, gltf, render, scene::Scene, Name, Object, PartTexture};

/// Signatures handed to [`object`] (when they parse) and [`scene`].
pub const OBJECT_SIGS: [&str; 6] = ["TTLP", "ITLP", "LXET", "TXET", "MOEG", "HSEM"];
pub const SCENE_SIG: &str = "SE3B";

/// True when `data` parses as an object (files of other engines share some codes).
pub fn is_object(data: &[u8]) -> bool {
    Object::parse(data).is_ok()
}

/// A blob-first object (`TTLP`, `ITLP`, `LXET`, `MOEG`) whose leading `u32` length runs
/// past the end of the file: the engine's object, truncated (its reader would read past
/// the end), so it is decoded as a failure instead of left unsupported.
pub fn is_truncated_object(data: &[u8]) -> bool {
    let blob_first = [
        onyx::PALETTE,
        onyx::PALETTE_INDEX,
        onyx::TEXELS,
        onyx::GEOMETRY,
    ];
    data.len() >= 8
        && blob_first.iter().any(|s| data.starts_with(s))
        && u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize > data.len() - 8
}

type PathIndex = Arc<HashMap<String, usize>>;

/// Lower-cased path → object index, built once per title (keyed by the object table's
/// address). Names and file paths differ in case in shipped titles.
fn paths(ctx: &Ctx) -> PathIndex {
    static CACHE: Mutex<Option<(usize, usize, PathIndex)>> = Mutex::new(None);
    let key = (ctx.objs.as_ptr() as usize, ctx.objs.len());
    let mut g = CACHE.lock().unwrap();
    if let Some((p, n, m)) = g.as_ref() {
        if (*p, *n) == key {
            return m.clone();
        }
    }
    let m: HashMap<String, usize> = ctx
        .objs
        .iter()
        .enumerate()
        .filter(|(_, o)| o.parent.is_none())
        .map(|(i, o)| (o.path.to_ascii_lowercase(), i))
        .collect();
    let m = Arc::new(m);
    *g = Some((key.0, key.1, m.clone()));
    m
}

/// The object a name refers to, parsed, with its index.
fn resolve(ctx: &Ctx, n: &Name) -> Option<(usize, Object)> {
    let p = n.rom_path()?;
    let j = *paths(ctx).get(&p.to_ascii_lowercase())?;
    Object::parse(ctx.bytes(j)).ok().map(|o| (j, o))
}

fn path_of(ctx: &Ctx, j: Option<usize>) -> Value {
    j.map_or(Value::Null, |j| json!(ctx.objs[j].path))
}

/// A texture's image: texels, palette and (4×4) palette index resolved by name.
struct Tex {
    decoded: Option<Decoded>,
    pairing: Value,
    error: Option<String>,
}

fn texture_image(ctx: &Ctx, texel: &Name, palette: &Name, param: u32) -> Tex {
    let mut pairing = json!({"how": "name", "texels": Value::Null, "palette": Value::Null});
    let Some((tj, Object::Texels(t))) = resolve(ctx, texel) else {
        return Tex {
            decoded: None,
            pairing,
            error: Some(format!("texels {} not found", texel.text())),
        };
    };
    pairing["texels"] = path_of(ctx, Some(tj));
    let pal = match resolve(ctx, palette) {
        Some((j, Object::Palette(p))) => {
            pairing["palette"] = path_of(ctx, Some(j));
            Some(p.data)
        }
        _ => None,
    };
    let idx = match t.index.as_ref().and_then(|n| resolve(ctx, n)) {
        Some((j, Object::PaletteIndex(p))) => {
            pairing["palette_index"] = path_of(ctx, Some(j));
            Some(p.data)
        }
        _ => None,
    };
    let needs_pal = TexFormat::from_code(t.format).palette_colors() > 0;
    if needs_pal && pal.is_none() && !palette.is_null() {
        pairing["note"] = json!(format!("palette {} not found", palette.text()));
    }
    match render::decode(&t, pal.as_deref(), idx.as_deref(), param) {
        Ok(d) => Tex {
            decoded: Some(d),
            pairing,
            error: None,
        },
        Err(e) => Tex {
            decoded: None,
            pairing,
            error: Some(e.to_string()),
        },
    }
}

/// A mesh part's geometry and texture as a glTF part.
fn mesh_part(
    ctx: &Ctx,
    n: usize,
    p: &onyx::MeshPart,
    embedded: Option<&Vec<u8>>,
    notes: &mut Vec<Value>,
) -> Option<gltf::Part> {
    // Geometry stored in the mesh file (the later layouts) or named by ROM path.
    let inline = p.display_list.as_ref().or(embedded);
    let (gj, g) = match inline {
        Some(d) => (
            None,
            onyx::Geometry {
                display_list: d.clone(),
            },
        ),
        None => match resolve(ctx, &p.geometry) {
            Some((gj, Object::Geometry(g))) => (Some(gj), g),
            _ => {
                notes.push(
                    json!({"part": n, "error": format!("geometry {} not found", p.geometry.text())}),
                );
                return None;
            }
        },
    };
    let commands = match g.commands() {
        Ok(c) => c,
        Err(e) => {
            notes.push(json!({"part": n, "error": e.to_string()}));
            return None;
        }
    };
    let (tex, texture_path, param) = match &p.texture {
        PartTexture::Inline { texel, palette } => (
            Some(texture_image(ctx, texel, palette, p.param)),
            Value::Null,
            p.param,
        ),
        PartTexture::Object(t) => match resolve(ctx, t) {
            Some((j, Object::Texture(x))) => (
                Some(texture_image(ctx, &x.texel, &x.palette, x.param | p.param)),
                path_of(ctx, Some(j)),
                x.param | p.param,
            ),
            _ if t.is_null() => (None, Value::Null, p.param),
            _ => {
                notes.push(json!({"part": n, "error": format!("texture {} not found", t.text())}));
                (None, Value::Null, p.param)
            }
        },
        // The texels object names its palette (the later layout).
        PartTexture::Texel(t) => {
            let palette = match resolve(ctx, t) {
                Some((_, Object::Texels(x))) => x.palette.unwrap_or_default(),
                _ => onyx::Name::default(),
            };
            (
                Some(texture_image(ctx, t, &palette, p.param)),
                Value::Null,
                p.param,
            )
        }
    };
    let mut note = json!({"part": n, "geometry": path_of(ctx, gj), "texture": texture_path});
    let mut bound = None;
    if let Some(t) = tex {
        note["texels"] = t.pairing;
        if let Some(e) = t.error {
            note["error"] = json!(e);
        }
        if let Some(d) = t.decoded {
            bound = Some(gltf::Bound {
                has_alpha: d.has_alpha,
                image: d.image,
                param,
            });
        }
    }
    notes.push(note);
    Some(gltf::Part {
        name: format!("part{n}"),
        commands,
        texture: bound,
        color: Some(p.colors[0]),
    })
}

/// One object file.
pub fn object(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-onyx");
    let o = &ctx.objs[i];
    let obj = match Object::parse(data) {
        Ok(x) => x,
        Err(e) => {
            out.errors.push(format!("{}: {e}", o.sig));
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(obj.to_bytes()));
    let mut info = onyx::json::object(&obj);
    json_file(ctx, &mut out, ex(o, ".json"), &info);
    match &obj {
        Object::Palette(p) => {
            png(
                ctx,
                &mut out,
                ex(o, ".palette.png"),
                &render::swatch(&p.colors(), 8),
            );
        }
        Object::Texels(t) => {
            // Direct-color texels render as they are; the others get a grey ramp here
            // (their textures render with the real palette), unless the texels name
            // their palette themselves (the later layout).
            let idx = t.index.as_ref().and_then(|n| match resolve(ctx, n) {
                Some((_, Object::PaletteIndex(p))) => Some(p.data),
                _ => None,
            });
            let pal = t.palette.as_ref().and_then(|n| match resolve(ctx, n) {
                Some((_, Object::Palette(p))) => Some(p.data),
                _ => None,
            });
            match render::decode(t, pal.as_deref(), idx.as_deref(), 0) {
                Ok(d) => png(ctx, &mut out, ex(o, ".png"), &d.image),
                Err(e) => out.errors.push(format!("decode: {e}")),
            }
        }
        Object::Texture(t) => {
            let r = texture_image(ctx, &t.texel, &t.palette, t.param);
            out.pairing = r.pairing;
            if let Some(e) = r.error {
                out.errors.push(e);
            }
            if let Some(d) = r.decoded {
                png(ctx, &mut out, ex(o, ".png"), &d.image);
            }
        }
        Object::Geometry(g) => match g.commands() {
            Ok(c) => {
                let e = gltf::export(&[gltf::Part {
                    name: o.name.clone(),
                    commands: c,
                    texture: None,
                    color: None,
                }]);
                info["triangles"] = json!(e.triangles);
                if !e.warnings.is_empty() {
                    info["warnings"] = json!(e.warnings);
                }
                file(ctx, &mut out, ex(o, ".glb"), &e.glb);
            }
            Err(e) => out.errors.push(e.to_string()),
        },
        Object::Mesh(m) => {
            let mut notes = Vec::new();
            let parts: Vec<_> = m
                .parts
                .iter()
                .enumerate()
                .filter_map(|(n, p)| mesh_part(ctx, n, p, m.embedded.get(n), &mut notes))
                .collect();
            out.pairing = json!({"how": "name", "parts": notes});
            if parts.is_empty() {
                out.errors.push("no part's geometry resolved".into());
            } else {
                let e = gltf::export(&parts);
                info["triangles"] = json!(e.triangles);
                file(ctx, &mut out, ex(o, ".glb"), &e.glb);
            }
        }
        Object::PaletteIndex(_) => {}
    }
    if let Some(m) = info.as_object_mut() {
        m.remove("colors");
        m.remove("parts");
    }
    out.info = info;
    out
}

/// An `SE3B` scene file (falls back to the generic framed model when it does not parse).
pub fn scene(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    let s = Scene::parse(data).ok()?;
    let mut out = Outcome::new("nds-onyx");
    verify(&mut out, ctx, data, Ok(s.to_bytes()));
    let j = onyx::json::scene(&s);
    out.info = json!({"blocks": s.blocks.len(), "version": s.version});
    json_file(ctx, &mut out, ex(&ctx.objs[i], ".json"), &j);
    Some(out)
}
