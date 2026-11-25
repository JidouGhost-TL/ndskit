//! Golden-corpus tests over real texture objects (see `CONVENTIONS.md`, "Corpus tests").
//!
//! Keys: `texobj-object` (a standalone TextureObject) and `texobj-container` (TexturePack,
//! TextureData). Each digest records the typed fields, whether the file writes back
//! byte-identically, and per texture a hash of the RGBA image the GX texture decoder
//! renders from its texels and first palette.
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, with_file_hash, Args, Digest};
use nds_g3d::tex::{decode_texture, TexParams};
use nds_texobj::{Form, Member, TexFile, TextureObject};
use serde_json::{json, Value};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn render(x: &TextureObject) -> formatkit_core::Result<String> {
    if x.format == 5 {
        return Ok("not-rendered".into());
    }
    let p = TexParams {
        tex_image_param: (x.format << 26) | (x.t_size << 23) | (x.s_size << 20),
        extra_param: 0,
    };
    let mut texels = x.texels.clone();
    texels.resize(p.data_size(), 0);
    let pal = x.palette.clone().unwrap_or_default();
    let d = decode_texture(p, &texels, &[], &[], &pal, (x.format != 7).then_some(0))
        .map_err(|e| malformed("render", e))?;
    let n = x.width() * x.rows() * 4;
    Ok(hash_bytes(&d.image.rgba[..n]))
}

fn object(x: &TextureObject, c: &mut BTreeSet<String>) -> formatkit_core::Result<Value> {
    c.insert(format!("format:{}", x.format));
    c.insert(format!(
        "palettes:{}",
        usize::from(x.palette.is_some()) + usize::from(x.palette2.is_some())
    ));
    if x.rows() < x.height_code() {
        c.insert("rows:short".into());
    }
    Ok(json!({
        "format": x.format,
        "width": x.width(),
        "height_code": x.height_code(),
        "rows": x.rows(),
        "palette_bytes": x.palette.as_ref().map(Vec::len),
        "palette2_bytes": x.palette2.as_ref().map(Vec::len),
        "rgba_hash": render(x)?,
    }))
}

struct Subject {
    container: bool,
}

impl Digest for Subject {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<Value> {
        let t = TexFile::parse(bytes).map_err(|e| malformed("texture object", e))?;
        let mut c = BTreeSet::new();
        let mut d = match (&t, self.container) {
            (TexFile::Object(x), false) => object(x, &mut c)?,
            (TexFile::Container(k), true) => {
                c.insert(format!("class:{}", String::from_utf8_lossy(&k.name)));
                c.insert(format!(
                    "form:{}",
                    if k.form == Form::Plain {
                        "plain"
                    } else {
                        "table"
                    }
                ));
                if k.tail > 0 {
                    c.insert("tail:zero".into());
                }
                let mut members = Vec::new();
                for m in &k.members {
                    members.push(match m {
                        Member::Object(x) => object(x, &mut c)?,
                        Member::Raw(b) => {
                            c.insert(format!(
                                "member:raw{}",
                                if b.is_empty() { "-empty" } else { "" }
                            ));
                            json!({"raw_bytes": b.len(), "hash": hash_bytes(b)})
                        }
                    });
                }
                json!({"class": String::from_utf8_lossy(&k.name), "members": members, "tail": k.tail})
            }
            _ => return Err(malformed("texture object", "wrong class for this key")),
        };
        let rt = t.to_bytes() == bytes;
        if !rt {
            c.insert("roundtrip:differs".into());
        }
        d["roundtrip_ok"] = json!(rt);
        d["coverage"] = json!(c);
        with_file_hash(d, bytes)
    }
}

#[test]
fn texobj_object_matches_spec() {
    formatkit_corpus_test::run_dir("texobj-object", &Subject { container: false });
}

#[test]
fn texobj_container_matches_spec() {
    formatkit_corpus_test::run_dir("texobj-container", &Subject { container: true });
}
