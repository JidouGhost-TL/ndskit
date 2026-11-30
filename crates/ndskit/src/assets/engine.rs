//! Engine formats without a NITRO-System header: the Onyx engine's 2D objects
//! (`nds-onyx::sprite`: AOBJ sprite animations, TBLS tile banks, BMP bitmaps), `nds-sad` (`sadl` stream audio),
//! `nds-texobj` (TextureObject / TexturePack / TextureData) and `nds-enginetext`
//! (`<INFO>` tag records, converter label headers, comment-led scripts, keyword
//! manifests), plus the `nds-engine-archive` chunk files that carry no members of their
//! own: `.REV` chunk files and sound bind lists.

use formatkit_core::Image;
use serde_json::json;

use super::decode::{ex, file, json_file, png, verify, Ctx, Outcome};
use ndskit::enginetext::{self as etext, CommentText, LabelDefs, Manifest, TagInfo};
use ndskit::g3d::tex::{decode_texture, TexParams};
use ndskit::onyx::sprite::{self, Sprite};
use ndskit::sad::Sad;
use ndskit::texobj::{TexFile, TextureObject};

/// The first engine decoder that recognizes `data`.
pub fn engine(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    sprite(ctx, i, data)
        .or_else(|| sad(ctx, i, data))
        .or_else(|| texobj(ctx, i, data))
        .or_else(|| enginetext(ctx, i, data))
        .or_else(|| rev(ctx, i, data))
        .or_else(|| soundlist(ctx, i, data))
        .or_else(|| rtx(ctx, i, data))
        .or_else(|| spotdata(ctx, i, data))
        .or_else(|| swdl(ctx, i, data))
        .or_else(|| smdl(ctx, i, data))
        .or_else(|| sedl(ctx, i, data))
        .or_else(|| cellref(ctx, i, data))
        .or_else(|| layout_table(ctx, i, data))
        .or_else(|| loch(ctx, i, data))
        .or_else(|| voice(ctx, i, data))
}

/// Engine voice stream (`STRM` without a NITRO header): WAV of the decoded frames.
pub fn voice(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    use ndskit::snd_wave::voice::{VoiceStream, PLAYER_TIMER};
    if !VoiceStream::probe(data) {
        return None;
    }
    let mut out = Outcome::new("nds-snd-wave");
    let s = match VoiceStream::parse(data) {
        Ok(s) => s,
        Err(e) => {
            out.errors.push(format!("voice stream: {e}"));
            return Some(out);
        }
    };
    verify(&mut out, ctx, data, Ok(s.to_bytes()));
    out.info = json!({"codec": "engine-voice", "bitrate": s.bitrate, "frames": s.frames.len(),
                      "samples": s.frames.len() * 640, "timer": PLAYER_TIMER,
                      "rate": VoiceStream::sample_rate()});
    match s.to_wav() {
        Ok(b) => file(ctx, &mut out, ex(&ctx.objs[i], ".wav"), &b),
        Err(e) => out.errors.push(format!("WAV: {e}")),
    }
    Some(out)
}

/// `CELL` sprite manifest: the character and palette file names as JSON. Files that
/// start with `CELL` in another layout are left to the other decoders.
pub fn cellref(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    use ndskit::engine_archive::cellref::CellRef;
    if !CellRef::probe(data) {
        return None;
    }
    let c = match CellRef::parse(data) {
        Ok(c) => c,
        Err(_) => return cellpack(ctx, i, data),
    };
    let mut out = Outcome::new("nds-engine-archive");
    verify(&mut out, ctx, data, c.to_bytes().map_err(|e| e.to_string()));
    let chars = String::from_utf8_lossy(&c.chars).into_owned();
    let pal = String::from_utf8_lossy(&c.palette).into_owned();
    out.info = json!({"flags": c.flags, "chars": chars, "palette": pal});
    json_file(
        ctx,
        &mut out,
        ex(&ctx.objs[i], ".json"),
        &json!({"format": "CELL", "flags": c.flags, "chars": chars, "palette": pal}),
    );
    Some(out)
}

/// `CELL` / `ANIM` LZ10-coded bank run: every bank decoded.
fn cellpack(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    use ndskit::engine_archive::cellref::CellPack;
    let p = CellPack::parse(data).ok()?;
    let mut out = Outcome::new("nds-engine-archive");
    verify(&mut out, ctx, data, Ok(p.to_bytes()));
    let o = &ctx.objs[i];
    for (n, b) in p.blocks.iter().enumerate() {
        let name = format!("{n:02}_{}", String::from_utf8_lossy(&b.tag).to_lowercase());
        match ndskit::compress::decode(&b.stream, b.decoded_size as usize) {
            Ok(d) if d.bytes.len() == b.decoded_size as usize => {
                file(ctx, &mut out, ex(o, &format!(".{name}.bin")), &d.bytes)
            }
            Ok(_) => out
                .errors
                .push(format!("CELL pack: {name} block decodes to the wrong size")),
            Err(e) => out.errors.push(format!("CELL pack: {name} block: {e}")),
        }
    }
    out.info = json!({"layout": "pack", "blocks": p.blocks.len()});
    Some(out)
}

/// `.bncl` / `.bnbl` / `.bnll` layout table: the records (and label strings) as JSON.
pub fn layout_table(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    use ndskit::engine_archive::bnxl::LayoutTable;
    if !LayoutTable::probe(data) {
        return None;
    }
    let mut out = Outcome::new("nds-engine-archive");
    let t = match LayoutTable::parse(data) {
        Ok(t) => t,
        Err(e) => {
            out.errors.push(format!("layout table: {e}"));
            return Some(out);
        }
    };
    verify(&mut out, ctx, data, t.to_bytes().map_err(|e| e.to_string()));
    let hex = |r: &Vec<u8>| r.iter().map(|b| format!("{b:02x}")).collect::<String>();
    out.info = json!({"kind": t.kind.name(), "records": t.records.len(), "stride": t.stride});
    json_file(
        ctx,
        &mut out,
        ex(&ctx.objs[i], ".json"),
        &json!({"format": "layout-table", "kind": t.kind.name(), "stride": t.stride,
                      "records": t.records.iter().map(hex).collect::<Vec<_>>(), "labels": t.labels()}),
    );
    Some(out)
}

/// `smdl` song: JSON of the header and chunk table, and every track payload.
pub fn smdl(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    use ndskit::engine_archive::smd::Smdl;
    if !Smdl::probe(data) {
        return None;
    }
    let mut out = Outcome::new("nds-engine-archive");
    let o = &ctx.objs[i];
    let s = match Smdl::parse(data) {
        Ok(s) => s,
        Err(e) => {
            out.errors.push(format!("smdl: {e}"));
            return Some(out);
        }
    };
    verify(&mut out, ctx, data, s.to_bytes().map_err(|e| e.to_string()));
    let tag = |t: &[u8; 4]| String::from_utf8_lossy(t).into_owned();
    out.info = json!({"id": s.id, "song": s.song_number(), "chunks": s.chunks.len()});
    let table: Vec<_> = s
        .chunks
        .iter()
        .map(|c| json!({"tag": tag(&c.tag), "size": c.payload.len()}))
        .collect();
    json_file(
        ctx,
        &mut out,
        ex(o, ".json"),
        &json!({"format": "smdl", "id": s.id, "name": s.name(), "song": s.song_number(), "chunks": table}),
    );
    for (n, c) in s.chunks.iter().enumerate() {
        let t = super::walk::safe_component(tag(&c.tag).trim());
        file(
            ctx,
            &mut out,
            ex(o, &format!(".chunks/{n:03}_{t}.bin")),
            &c.payload,
        );
    }
    Some(out)
}

/// `sedl` sound-effect sequences: JSON of the slot table and tracks, and every track
/// chunk payload.
pub fn sedl(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    use ndskit::engine_archive::smd::Sedl;
    if !Sedl::probe(data) {
        return None;
    }
    let mut out = Outcome::new("nds-engine-archive");
    let o = &ctx.objs[i];
    let s = match Sedl::parse(data) {
        Ok(s) => s,
        Err(e) => {
            out.errors.push(format!("sedl: {e}"));
            return Some(out);
        }
    };
    verify(&mut out, ctx, data, s.to_bytes().map_err(|e| e.to_string()));
    let tag = |t: &[u8; 4]| String::from_utf8_lossy(t).into_owned();
    out.info = json!({"id": s.id, "slots": s.slots.len(), "tracks": s.tracks.len(), "tail": s.tail.len(),
                      "chunk_list": s.chunks.is_some()});
    let tracks: Vec<_> = s.tracks.iter().map(|t| {
        json!({"chunks": t.chunks.iter().map(|c| json!({"tag": tag(&c.tag), "size": c.payload.len()})).collect::<Vec<_>>()})
    }).collect();
    json_file(
        ctx,
        &mut out,
        ex(o, ".json"),
        &json!({"format": "sedl", "id": s.id, "name": s.name(), "slots": s.slots, "tracks": tracks,
                      "tail_len": s.tail.len()}),
    );
    for (n, t) in s.tracks.iter().enumerate() {
        for (k, c) in t.chunks.iter().enumerate() {
            let tg = super::walk::safe_component(tag(&c.tag).trim());
            file(
                ctx,
                &mut out,
                ex(o, &format!(".tracks/{n:03}_{k:02}_{tg}.bin")),
                &c.payload,
            );
        }
    }
    if let Some(c) = &s.chunks {
        for (k, x) in c.chunks.iter().enumerate().filter(|&(k, _)| k != c.seq) {
            let tg = super::walk::safe_component(tag(&x.tag).trim());
            file(
                ctx,
                &mut out,
                ex(o, &format!(".chunks/{k:02}_{tg}.bin")),
                &x.payload,
            );
        }
    }
    if !s.tail.is_empty() {
        file(ctx, &mut out, ex(o, ".tail.bin"), &s.tail);
    }
    Some(out)
}

/// `swdl` sound bank: JSON of the header fields and chunk table, and every chunk payload.
pub fn swdl(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    use ndskit::engine_archive::swdl::Swdl;
    if !Swdl::probe(data) {
        return None;
    }
    let mut out = Outcome::new("nds-engine-archive");
    let o = &ctx.objs[i];
    let s = match Swdl::parse(data) {
        Ok(s) => s,
        Err(e) => {
            out.errors.push(format!("swdl: {e}"));
            return Some(out);
        }
    };
    verify(&mut out, ctx, data, s.to_bytes().map_err(|e| e.to_string()));
    let tag = |t: &[u8; 4]| String::from_utf8_lossy(t).into_owned();
    out.info = json!({"id": s.id, "mode": s.mode(), "waves": s.wave_slots(),
                      "programs": s.program_slots(), "chunks": s.chunks.len()});
    let table: Vec<_> = s
        .chunks
        .iter()
        .map(|c| json!({"tag": tag(&c.tag), "size": c.payload.len()}))
        .collect();
    json_file(
        ctx,
        &mut out,
        ex(o, ".json"),
        &json!({"format": "swdl", "id": s.id, "name": s.name(), "mode": s.mode(),
                "wave_slots": s.wave_slots(), "program_slots": s.program_slots(), "chunks": table}),
    );
    for (n, c) in s.chunks.iter().enumerate() {
        let t = super::walk::safe_component(tag(&c.tag).trim());
        file(
            ctx,
            &mut out,
            ex(o, &format!(".chunks/{n:02}_{t}.bin")),
            &c.payload,
        );
    }
    Some(out)
}

/// `LOCH` string table: the selected section's strings as JSON.
pub fn loch(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    use ndskit::enginetext::loch::Loch;
    if !Loch::probe(data) {
        return None;
    }
    let mut out = Outcome::new("nds-enginetext");
    let l = match Loch::parse(data) {
        Ok(l) => l,
        Err(e) => {
            out.errors.push(format!("LOCH: {e}"));
            return Some(out);
        }
    };
    verify(&mut out, ctx, data, l.to_bytes().map_err(|e| e.to_string()));
    let texts = l.texts();
    out.info = json!({"kind": "loch", "sections": l.sections.len(), "strings": texts.len()});
    json_file(
        ctx,
        &mut out,
        ex(&ctx.objs[i], ".json"),
        &json!({"format": "LOCH", "selected": l.selected, "strings": texts}),
    );
    Some(out)
}

/// `.rtx` string table (a `TXET` code that is not an Onyx texture object).
pub fn rtx(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    use ndskit::enginetext::rtx::Rtx;
    if !Rtx::probe(data) {
        return None;
    }
    let mut out = Outcome::new("nds-enginetext");
    out.format = Some("rtx".into());
    let o = &ctx.objs[i];
    match Rtx::parse(data) {
        Ok(t) => {
            verify(&mut out, ctx, data, t.to_bytes().map_err(|e| e.to_string()));
            out.info = json!({"kind": "rtx", "strings": t.strings.len()});
            json_file(ctx, &mut out, ex(o, ".json"), &t.to_json());
        }
        Err(e) => out.errors.push(format!("rtx: {e}")),
    }
    Some(out)
}

/// `SDAT`-signed record pack (no NITRO header): the index as JSON and every record payload.
pub fn spotdata(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    use ndskit::engine_archive::spotdata::SpotData;
    if !SpotData::probe(data) {
        return None;
    }
    let mut out = Outcome::new("nds-engine-archive");
    let o = &ctx.objs[i];
    let s = match SpotData::parse(data) {
        Ok(s) => s,
        Err(e) => {
            out.errors.push(format!("SDAT record pack: {e}"));
            return Some(out);
        }
    };
    verify(&mut out, ctx, data, s.to_bytes().map_err(|e| e.to_string()));
    out.info = json!({"records": s.records.len(), "version": s.version});
    let index: Vec<_> = s
        .records
        .iter()
        .map(|r| json!({"id": r.id, "kind": r.kind, "size": r.payload.len()}))
        .collect();
    json_file(
        ctx,
        &mut out,
        ex(o, ".json"),
        &json!({"format": "SDAT-record-pack", "version": s.version, "records": index}),
    );
    for (n, r) in s.records.iter().enumerate() {
        file(
            ctx,
            &mut out,
            ex(
                o,
                &format!(".records/{n:04}_{:04x}_{:04x}.bin", r.id, r.kind),
            ),
            &r.payload,
        );
    }
    Some(out)
}

/// `.REV` chunk file: JSON of the header and chunk table, and every chunk payload.
pub fn rev(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    use ndskit::engine_archive::rev::Rev;
    if !Rev::probe(data) {
        return None;
    }
    let mut out = Outcome::new("nds-engine-archive");
    let o = &ctx.objs[i];
    let r = match Rev::parse(data) {
        Ok(r) => r,
        Err(e) => {
            out.errors.push(format!(".REV: {e}"));
            return Some(out);
        }
    };
    verify(&mut out, ctx, data, r.to_bytes().map_err(|e| e.to_string()));
    let tag = |t: &[u8; 4]| String::from_utf8_lossy(t).into_owned();
    out.info =
        json!({"kind": r.kind, "family": r.family, "name": r.name_str(), "chunks": r.chunks.len()});
    let table: Vec<_> = r
        .chunks
        .iter()
        .map(|c| json!({"tag": tag(&c.tag), "size": c.payload.len()}))
        .collect();
    json_file(
        ctx,
        &mut out,
        ex(o, ".json"),
        &json!({"format": ".REV", "kind": r.kind, "family": r.family, "name": r.name_str(),
                "chunks": table, "tail_len": r.tail.len()}),
    );
    for (n, c) in r.chunks.iter().enumerate() {
        let t = super::walk::safe_component(&tag(&c.tag));
        file(
            ctx,
            &mut out,
            ex(o, &format!(".chunks/{n:04}_{t}.bin")),
            &c.payload,
        );
    }
    Some(out)
}

/// Sound bind list: the wave, bank and sequence ids as JSON.
pub fn soundlist(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    use ndskit::engine_archive::soundlist::SoundList;
    if !SoundList::probe(data) {
        return None;
    }
    let mut out = Outcome::new("nds-engine-archive");
    let o = &ctx.objs[i];
    let s = match SoundList::parse(data) {
        Ok(s) => s,
        Err(e) => {
            out.errors.push(format!("sound bind list: {e}"));
            return Some(out);
        }
    };
    verify(&mut out, ctx, data, s.to_bytes().map_err(|e| e.to_string()));
    out.info = json!({"waves": s.waves.len(), "banks": s.banks.len(), "seqs": s.seqs.len()});
    json_file(
        ctx,
        &mut out,
        ex(o, ".json"),
        &json!({"format": "sound-bind-list", "waves": s.waves, "banks": s.banks, "seqs": s.seqs}),
    );
    Some(out)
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
pub fn sprite(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    sprite::probe(data)?;
    let mut out = Outcome::new("nds-onyx");
    let o = &ctx.objs[i];
    let obj = match Sprite::parse(data) {
        Ok(Some(obj)) => obj,
        Ok(None) => return None,
        Err(e) => {
            out.errors
                .push(format!("{}: {e}", sprite::probe(data)?.name()));
            return Some(out);
        }
    };
    verify(&mut out, ctx, data, Ok(obj.to_bytes()));
    let v = obj.to_json();
    out.info = json!({"class": obj.kind().name(), "revision": v["revision"]});
    json_file(ctx, &mut out, ex(o, ".json"), &v);
    match &obj {
        Sprite::Aobj(a) => {
            out.info["animations"] = json!(a.animations.len());
            out.info["frames"] = json!(a.frame_count());
        }
        Sprite::Tbls(t) => match t.tile_data() {
            Ok(d) => file(ctx, &mut out, ex(o, ".tiles.bin"), &d),
            Err(e) => out.errors.push(format!("TBLS data: {e}")),
        },
        Sprite::Bmp(b) => match b.pixels() {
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

/// The colors of the palette object (`TTLP`) a bitmap names, or a grey ramp when it is
/// not found.
fn palette(ctx: &Ctx, i: usize, name: &[u8]) -> (Vec<u16>, Option<String>) {
    let want = format!("/{}", String::from_utf8_lossy(name).replace('\\', "/"));
    let found = ctx
        .objs
        .iter()
        .enumerate()
        .find(|(j, p)| *j != i && p.path.eq_ignore_ascii_case(&want))
        .and_then(|(j, p)| match ndskit::onyx::Object::parse(ctx.bytes(j)) {
            Ok(ndskit::onyx::Object::Palette(pal)) => Some((pal.colors(), p.path.clone())),
            _ => None,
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
