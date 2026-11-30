//! JSON views of parsed objects and scenes.
#[allow(unused_imports)]
use crate::prelude::*;
use serde_json::{json, Value};

use crate::scene::Scene;
use crate::{Name, Object, PartTexture, TexelData, Texels};

fn name(n: &Name) -> Value {
    if n.is_null() {
        Value::Null
    } else {
        json!(n.text())
    }
}

fn opt(n: &Option<Name>) -> Value {
    n.as_ref().map_or(Value::Null, name)
}

/// The object's fields (byte runs as their sizes).
pub fn object(o: &Object) -> Value {
    let mut v = match o {
        Object::Palette(p) => json!({
            "type": "palette",
            "colors": p.colors().iter().map(|c| format!("{c:04x}")).collect::<Vec<_>>(),
            "extra": p.extra,
        }),
        Object::PaletteIndex(p) => json!({"type": "palette_index", "bytes": p.data.len()}),
        Object::Texels(t) => {
            let (stored, size, flag) = match &t.data {
                TexelData::Plain(d) => (d.len(), None, None),
                TexelData::Flagged {
                    size,
                    compressed,
                    data,
                } => (data.len(), Some(*size), Some(*compressed)),
            };
            json!({
                "type": "texels",
                "format": t.format,
                "format_name": nds_g3d::tex::TexFormat::from_code(t.format).name(),
                "width": t.width,
                "height": t.height,
                "stored_bytes": stored,
                "size": size,
                "compressed_flag": flag,
                "compressed": t.compressed(),
                "palette_index": opt(&t.index),
            })
        }
        Object::Texture(t) => json!({
            "type": "texture",
            "texels": name(&t.texel),
            "palette": name(&t.palette),
            "extra": opt(&t.extra),
            "param": format!("{:08x}", t.param),
        }),
        Object::Geometry(g) => json!({
            "type": "geometry",
            "display_list_bytes": g.display_list.len(),
        }),
        Object::Mesh(m) => json!({
            "type": "mesh",
            "parts": m.parts.iter().map(|p| {
                let mut v = json!({
                    "geometry": name(&p.geometry),
                    "param": format!("{:08x}", p.param),
                    "colors": p.colors.iter().map(|c| format!("{c:04x}")).collect::<Vec<_>>(),
                    "extra": name(&p.extra),
                });
                if let Some(k) = p.geometry_key {
                    v["geometry_key"] = json!(format!("{k:08x}"));
                }
                if let Some(d) = &p.display_list {
                    v["display_list_bytes"] = json!(d.len());
                }
                match &p.texture {
                    PartTexture::Inline { texel, palette } => {
                        v["texels"] = name(texel);
                        v["palette"] = name(palette);
                    }
                    PartTexture::Object(t) => v["texture"] = name(t),
                    PartTexture::Texel(t) => v["texels"] = name(t),
                }
                v
            }).collect::<Vec<_>>(),
        }),
    };
    if let Object::Palette(p) = o {
        if !p.unread.is_empty() {
            v["unread_bytes"] = json!(p.unread.len());
        }
    }
    if let Object::Mesh(m) = o {
        if !m.embedded.is_empty() {
            v["embedded_geometry_bytes"] =
                json!(m.embedded.iter().map(|d| d.len()).collect::<Vec<_>>());
        }
    }
    if let Object::Texels(Texels {
        palette: Some(p), ..
    }) = o
    {
        v["palette"] = name(p);
    }
    v["signature"] = json!(String::from_utf8_lossy(&o.signature()));
    v["layout"] = json!(o.layout());
    v
}

/// A scene's blocks: kind, offset, size, payload words, and the strings found in them.
pub fn scene(s: &Scene) -> Value {
    let offs = s.offsets();
    let strings = s.strings();
    json!({
        "signature": "SE3B",
        "version": s.version,
        "root": s.root,
        "blocks": s.blocks.iter().enumerate().map(|(i, b)| {
            let words: Vec<u32> = b.payload.chunks_exact(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            json!({
                "kind": b.kind,
                "offset": offs[i],
                "size": 8 + b.payload.len(),
                "words": if b.payload.len() % 4 == 0 { json!(words) } else { Value::Null },
                "strings": strings.iter().filter(|x| x.0 == i)
                    .map(|x| json!({"at": x.1, "text": x.2})).collect::<Vec<_>>(),
            })
        }).collect::<Vec<_>>(),
    })
}
