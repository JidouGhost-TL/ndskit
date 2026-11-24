//! Decoder for `nds-nspace`: nSpace engine `BDL0` model files.

use serde_json::json;

use super::decode::{ex, json_file, png, verify, Ctx, Outcome};
use ndskit::nspace::{name_text, ModelFile, Textures};

/// True when `data` parses as a `BDL0` model file.
pub fn is_model(data: &[u8]) -> bool {
    ModelFile::parse(data).is_ok()
}

/// A `BDL0` file: structure JSON and its `TEX0` textures as PNG (palettes from the
/// models' bindings where they name them, else guessed).
pub fn bdl0(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let o = &ctx.objs[i];
    let mut out = Outcome::new("nds-nspace");
    let m = match ModelFile::parse(data) {
        Ok(m) => m,
        Err(e) => {
            out.errors.push(format!("BDL0: {e}"));
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(m.to_bytes()));
    json_file(ctx, &mut out, ex(o, ".json"), &m.to_json());
    let mut pairs = Vec::new();
    if let Some(t) = m.textures.as_ref().and_then(Textures::set) {
        for (ti, pi, bound) in m.texture_pairs() {
            let tn = name_text(&t.dict_tex.entries[ti].name);
            let pn = pi.map(|p| name_text(&t.dict_pltt.entries[p].name));
            match t.decode(ti, pi) {
                Ok(d) => {
                    let safe = super::walk::safe_component;
                    let suffix = match &pn {
                        Some(p) => format!(".{}.{}.png", safe(&tn), safe(p)),
                        None => format!(".{}.png", safe(&tn)),
                    };
                    png(ctx, &mut out, ex(o, &suffix), &d.image)
                }
                Err(e) => out.errors.push(format!("texture {tn}: {e}")),
            }
            pairs.push(json!({"texture": tn, "palette": pn, "bound": bound}));
        }
    }
    out.info = json!({"version": m.version, "models": m.models.len(),
                      "textures": m.textures.is_some()});
    if !pairs.is_empty() {
        out.pairing = json!({"how": "model bindings, else guessed", "pairs": pairs});
    }
    out
}
