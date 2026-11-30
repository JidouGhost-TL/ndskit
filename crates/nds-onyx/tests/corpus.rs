//! Golden-corpus tests over Onyx engine objects and scenes (see `CONVENTIONS.md`,
//! "Corpus tests").
//!
//! Keys, one digest each:
//!
//! - `onyx-palette` (`TTLP`), `onyx-palette-index` (`ITLP`), `onyx-texels` (`LXET`),
//!   `onyx-texture` (`TXET`), `onyx-geometry` (`MOEG`), `onyx-mesh` (`HSEM`): one object
//!   file each, its fields, its layout variant and whether it writes back exactly;
//!   texels and geometry also hash their decoded output (texels through a grey ramp,
//!   geometry as the triangles of the interpreted display list).
//! - `onyx-scene` (`SE3B`): the block chain and its strings.
//! - `onyx-texture-render`: a `TXET` file with its texels, palette and (4×4) palette
//!   index named in `args`, rendered.
//!
//! - `onyx-aobj` (`JBOA`), `onyx-tbls` (`SLBT`), `onyx-bmp` (`" PMB"`): the 2D objects,
//!   their fields and revision, whether they write back exactly, and a hash of the
//!   decoded data (the animation tree, the decompressed tiles, the bitmap's indices).
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{corpus_root, hash_bytes, with_file_hash, Args, Digest};
use nds_onyx::scene::Scene;
use nds_onyx::sprite::{self, Aobj, Bmp, Kind, Tbls};
use nds_onyx::{gltf, json as ojson, render, Object, PartTexture, TexelData};
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn finish(mut v: Value, cov: BTreeSet<String>, bytes: &[u8]) -> formatkit_core::Result<Value> {
    v["coverage"] = json!(cov);
    with_file_hash(v, bytes)
}

/// One object type.
struct ObjectSubject(&'static [u8; 4]);

impl Digest for ObjectSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        if bytes.get(..4) != Some(&self.0[..]) {
            return Err(malformed("signature", "other object type"));
        }
        let o = Object::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut cov = BTreeSet::new();
        let roundtrip_ok = o.to_bytes() == bytes;
        if !roundtrip_ok {
            cov.insert("roundtrip:differs".to_string());
        }
        cov.insert(format!("layout:{}", o.layout()));
        let mut v = ojson::object(&o);
        v["roundtrip_ok"] = json!(roundtrip_ok);
        match &o {
            Object::Palette(p) => {
                v["colors"] = json!(p.colors().len());
                v["data_hash"] = json!(hash_bytes(&p.data));
                if p.data.len() % 2 == 1 {
                    cov.insert("colors:odd-size".into());
                }
                if p.extra.is_some_and(|x| x != 0) {
                    cov.insert("extra:nonzero".into());
                }
            }
            Object::PaletteIndex(p) => {
                v["data_hash"] = json!(hash_bytes(&p.data));
            }
            Object::Texels(t) => {
                cov.insert(format!("format:{}", t.format));
                if t.compressed() {
                    cov.insert("texels:compressed".into());
                }
                if let TexelData::Flagged { compressed, .. } = t.data {
                    cov.insert(format!("flag:{compressed}"));
                }
                if t.width != t.height {
                    cov.insert("shape:non-square".into());
                }
                let texels = t.texels().map_err(|e| malformed("texels", e))?;
                v["texel_hash"] = json!(hash_bytes(&texels));
                if t.format != 5 {
                    let d = render::decode(t, None, None, 0).map_err(|e| malformed("decode", e))?;
                    v["grey_rgba_hash"] = json!(hash_bytes(&d.image.rgba));
                }
            }
            Object::Texture(t) => {
                if t.palette.is_null() {
                    cov.insert("palette:null".into());
                }
                if t.extra.as_ref().is_some_and(|n| !n.is_null()) {
                    cov.insert("extra:named".into());
                }
                for (bit, a) in [
                    (16, "repeat-s"),
                    (17, "repeat-t"),
                    (18, "flip-s"),
                    (19, "flip-t"),
                    (29, "color0-transparent"),
                ] {
                    if t.param & 1 << bit != 0 {
                        cov.insert(format!("param:{a}"));
                    }
                }
            }
            Object::Geometry(g) => {
                let cmds = g.commands().map_err(|e| malformed("display list", e))?;
                let e = gltf::export(&[gltf::Part {
                    name: "geometry".into(),
                    commands: cmds.clone(),
                    texture: None,
                    color: None,
                }]);
                let mut kinds = BTreeSet::new();
                for c in &cmds {
                    let k = format!("{c:?}");
                    kinds.insert(k.split(['(', ' ']).next().unwrap_or("").to_string());
                }
                for k in &kinds {
                    cov.insert(format!("cmd:{k}"));
                }
                v["commands"] = json!(cmds.len());
                v["triangles"] = json!(e.triangles);
                v["glb_hash"] = json!(hash_bytes(&e.glb));
                v["warnings"] = json!(e.warnings);
            }
            Object::Mesh(m) => {
                cov.insert(format!("parts:{}", m.parts.len().min(4)));
                if m.parts.iter().any(|p| match &p.texture {
                    PartTexture::Object(n) | PartTexture::Texel(n) => n.is_null(),
                    PartTexture::Inline { texel, .. } => texel.is_null(),
                }) {
                    cov.insert("texture:null".into());
                }
                if m.parts.iter().any(|p| !p.extra.is_null()) {
                    cov.insert("extra:named".into());
                }
            }
        }
        finish(v, cov, bytes)
    }
}

struct SceneSubject;

impl Digest for SceneSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let s = Scene::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut cov = BTreeSet::new();
        let roundtrip_ok = s.to_bytes() == bytes;
        if !roundtrip_ok {
            cov.insert("roundtrip:differs".to_string());
        }
        for b in &s.blocks {
            cov.insert(format!("block:{}", b.kind));
        }
        cov.insert(format!("version:{}", s.version));
        let j = ojson::scene(&s);
        let v = json!({
            "version": s.version,
            "root": s.root,
            "kinds": s.blocks.iter().map(|b| b.kind).collect::<Vec<_>>(),
            "strings": s.strings().len(),
            "json_hash": hash_bytes(&serde_json::to_vec(&j).unwrap()),
            "roundtrip_ok": roundtrip_ok,
        });
        finish(v, cov, bytes)
    }
}

const TEXTURE_RENDER: &str = "onyx-texture-render";

fn sidecar(args: &Args, role: &str) -> formatkit_core::Result<Option<Vec<u8>>> {
    let Some(name) = args.str(role) else {
        return Ok(None);
    };
    let path = corpus_root(&format!("{TEXTURE_RENDER} {role} sidecar"))
        .ok_or_else(|| malformed("corpus", "no corpus configured"))?
        .join(TEXTURE_RENDER)
        .join(name);
    std::fs::read(&path)
        .map(Some)
        .map_err(|e| malformed(role, e))
}

struct TextureRenderSubject;

impl Digest for TextureRenderSubject {
    fn digest(&self, bytes: &[u8], args: &Args) -> formatkit_core::Result<Value> {
        if args.str("primary") != Some("texture") {
            return Err(malformed("args", "missing primary role"));
        }
        let Object::Texture(t) = Object::parse(bytes).map_err(|e| malformed("texture", e))? else {
            return Err(malformed("texture", "not a TXET object"));
        };
        let mut cov = BTreeSet::new();
        let parse = |role: &str| -> formatkit_core::Result<Option<Object>> {
            sidecar(args, role)?
                .map(|b| Object::parse(&b).map_err(|e| malformed(role, e)))
                .transpose()
        };
        let Some(Object::Texels(x)) = parse("texels")? else {
            return Err(malformed("texels", "missing or not LXET"));
        };
        let pal = match parse("palette")? {
            Some(Object::Palette(p)) => Some(p.data),
            Some(_) => return Err(malformed("palette", "not TTLP")),
            None => {
                cov.insert("member:palette-absent".into());
                None
            }
        };
        let idx = match parse("index")? {
            Some(Object::PaletteIndex(p)) => Some(p.data),
            Some(_) => return Err(malformed("index", "not ITLP")),
            None => None,
        };
        cov.insert(format!("format:{}", x.format));
        if x.compressed() {
            cov.insert("texels:compressed".into());
        }
        let d = render::decode(&x, pal.as_deref(), idx.as_deref(), t.param)
            .map_err(|e| malformed("decode", e))?;
        if d.has_alpha {
            cov.insert("alpha".into());
        }
        let v = json!({
            "width": d.image.width,
            "height": d.image.height,
            "rgba_hash": hash_bytes(&d.image.rgba),
            "missing_colors": d.missing_colors,
        });
        finish(v, cov, bytes)
    }
}

#[test]
fn onyx_palette_matches_spec() {
    formatkit_corpus_test::run_dir("onyx-palette", &ObjectSubject(b"TTLP"));
}

#[test]
fn onyx_palette_index_matches_spec() {
    formatkit_corpus_test::run_dir("onyx-palette-index", &ObjectSubject(b"ITLP"));
}

#[test]
fn onyx_texels_matches_spec() {
    formatkit_corpus_test::run_dir("onyx-texels", &ObjectSubject(b"LXET"));
}

#[test]
fn onyx_texture_matches_spec() {
    formatkit_corpus_test::run_dir("onyx-texture", &ObjectSubject(b"TXET"));
}

#[test]
fn onyx_geometry_matches_spec() {
    formatkit_corpus_test::run_dir("onyx-geometry", &ObjectSubject(b"MOEG"));
}

#[test]
fn onyx_mesh_matches_spec() {
    formatkit_corpus_test::run_dir("onyx-mesh", &ObjectSubject(b"HSEM"));
}

#[test]
fn onyx_scene_matches_spec() {
    formatkit_corpus_test::run_dir("onyx-scene", &SceneSubject);
}

#[test]
fn onyx_texture_render_matches_spec() {
    formatkit_corpus_test::run_dir(TEXTURE_RENDER, &TextureRenderSubject);
}

// ------------------------------------------------------------------ 2D objects

struct SpriteSubject(Kind);

fn sprite_aobj(bytes: &[u8], c: &mut BTreeSet<String>) -> formatkit_core::Result<Value> {
    let a = Aobj::parse(bytes).map_err(|e| malformed("AOBJ", e))?;
    c.insert(format!("revision:{}", a.revision.name()));
    let parts: usize = a
        .animations
        .iter()
        .flat_map(|x| &x.frames)
        .map(|f| f.parts.len())
        .sum();
    let rects: usize = a
        .animations
        .iter()
        .flat_map(|x| &x.frames)
        .map(|f| f.rects.len())
        .sum();
    let extra: usize = a
        .animations
        .iter()
        .flat_map(|x| &x.frames)
        .map(|f| f.extra.len())
        .sum();
    c.insert(format!("palettes:{}", a.palettes.len().min(2)));
    c.insert(format!(
        "animations:{}",
        if a.animations.len() > 1 {
            "several"
        } else {
            "one-or-none"
        }
    ));
    if rects > 0 {
        c.insert("frames:rects".into());
    }
    if extra > 0 {
        c.insert("frames:extra".into());
    }
    if a.tile_bank.contains(&b'\\') {
        c.insert("names:backslash".into());
    }
    let tree = serde_json::to_vec(&a.to_json()).map_err(|e| malformed("json", e))?;
    Ok(json!({
        "revision": a.revision.name(),
        "tile_bytes": a.tile_bytes,
        "attr": [a.attr_a, a.attr_b],
        "bounds": a.bounds,
        "flags": a.flags,
        "palettes": a.palettes.len(),
        "animations": a.animations.len(),
        "frames": a.frame_count(),
        "parts": parts,
        "rects": rects,
        "extra_bytes": extra,
        "tree_hash": hash_bytes(&tree),
        "roundtrip_ok": a.to_bytes() == bytes,
    }))
}

fn sprite_tbls(bytes: &[u8], c: &mut BTreeSet<String>) -> formatkit_core::Result<Value> {
    let t = Tbls::parse(bytes).map_err(|e| malformed("TBLS", e))?;
    c.insert(format!("revision:{}", t.revision.name()));
    c.insert(format!("compressed:{}", t.compressed == 1));
    if t.data_size == 0 {
        c.insert("data:empty".into());
    }
    let data = t.tile_data().map_err(|e| malformed("TBLS data", e))?;
    Ok(json!({
        "revision": t.revision.name(),
        "data_size": t.data_size,
        "compressed": t.compressed == 1,
        "entries": t.entries.as_ref().map(Vec::len),
        "data_hash": hash_bytes(&data),
        "roundtrip_ok": t.to_bytes() == bytes,
    }))
}

fn sprite_bmp(bytes: &[u8], c: &mut BTreeSet<String>) -> formatkit_core::Result<Value> {
    let b = Bmp::parse(bytes).map_err(|e| malformed("BMP", e))?;
    c.insert(format!("revision:{}", b.revision.name()));
    let px = b.pixels().map_err(|e| malformed("BMP pixels", e))?;
    if let Some((w, h)) = b.size {
        let area = i64::from(w) * i64::from(h);
        c.insert(format!(
            "pixels:{}",
            match px.len() as i64 {
                0 => "empty",
                n if n == area => "width-by-height",
                n if n < area => "short",
                _ => "long",
            }
        ));
    }
    if b.palette.is_empty() {
        c.insert("palette:default".into());
    }
    Ok(json!({
        "revision": b.revision.name(),
        "size": b.size.map(|s| [s.0, s.1]),
        "stored_bytes": b.payload.len(),
        "pixel_bytes": px.len(),
        "pixel_hash": hash_bytes(&px),
        "palette": sprite::lossy(&b.palette),
        "roundtrip_ok": b.to_bytes() == bytes,
    }))
}

impl Digest for SpriteSubject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        if sprite::probe(bytes) != Some(self.0) {
            return Err(malformed(self.0.name(), "signature"));
        }
        let mut c = BTreeSet::new();
        let mut d = match self.0 {
            Kind::Aobj => sprite_aobj(bytes, &mut c)?,
            Kind::Tbls => sprite_tbls(bytes, &mut c)?,
            Kind::Bmp => sprite_bmp(bytes, &mut c)?,
        };
        if d["roundtrip_ok"] != json!(true) {
            c.insert("roundtrip:differs".into());
        }
        d["coverage"] = json!(c);
        with_file_hash(d, bytes)
    }
}

#[test]
fn onyx_sprite_aobj_matches_spec() {
    formatkit_corpus_test::run_dir("onyx-aobj", &SpriteSubject(Kind::Aobj));
}

#[test]
fn onyx_sprite_tbls_matches_spec() {
    formatkit_corpus_test::run_dir("onyx-tbls", &SpriteSubject(Kind::Tbls));
}

#[test]
fn onyx_sprite_bmp_matches_spec() {
    formatkit_corpus_test::run_dir("onyx-bmp", &SpriteSubject(Kind::Bmp));
}
