//! Per-format decode, export and round-trip verification.
//!
//! Every decoder gets the object's content bytes and returns an [`Outcome`]: the export
//! files it wrote, structured facts for the row, the pairing it chose (for formats that
//! need other files to render), and, with `--verify`, whether the format crate writes
//! the parsed model back byte-identically.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use formatkit_core::Image;
use serde_json::{json, Value};

use super::pair::{self, Pick};
use super::walk::Obj;
use super::{Opts, Sink};
use ndskit::g2d::{
    self, Bpp, CharacterData, CharacterFile, Mapping, PaletteFile, PaletteOptions, ScreenData,
    ScreenFile, SheetOptions,
};
use ndskit::g2d_cell::{self, render as cell_render};
use ndskit::g3d::{self, G3dFile, TexSet};
use ndskit::g3d_anim::{self, AnyAnim};
use ndskit::snd;
use ndskit::snd_wave;

/// True when `data` opens with a NUL-terminated name of 5 to 15 printable characters
/// zero-padded to 16 bytes and has more after it: a record whose first field is a name,
/// not a magic, so its first four bytes say nothing about its format (files of one
/// layout would otherwise scatter over their names' first four letters, and land on
/// real formats' signatures).
pub(super) fn name_led(data: &[u8]) -> bool {
    let Some(k) = data.iter().take(16).position(|&b| b == 0) else {
        return false;
    };
    data.len() > 16
        && k >= 5
        && data[..k].iter().all(|c| (0x20..0x7F).contains(c))
        && data[k..16].iter().all(|&b| b == 0)
}

/// What decoding one object produced.
#[derive(Default)]
pub struct Outcome {
    pub decoder: Option<&'static str>,
    /// `decoded`, `container`, `unsupported`, `error`.
    pub status: &'static str,
    pub exports: Vec<String>,
    pub errors: Vec<String>,
    pub verified: Option<bool>,
    pub verify_note: Option<String>,
    /// The re-encoded bytes, kept when [`Opts::keep_written`] is set.
    pub written: Option<Vec<u8>>,
    pub info: Value,
    pub pairing: Value,
    /// The row's `format` when it is not the signature: a decoder whose format shares
    /// its four characters with an unrelated one names its own (`rtx`, ...).
    pub format: Option<String>,
}

impl Outcome {
    pub(super) fn new(decoder: &'static str) -> Self {
        Self {
            decoder: Some(decoder),
            status: "decoded",
            info: Value::Null,
            pairing: Value::Null,
            ..Default::default()
        }
    }
}

/// A model export cached for the animations that pair with it.
pub struct ModelGlb {
    glb: Vec<u8>,
    opts: g3d_anim::gltf::GltfOptions,
    nodes: usize,
    name: String,
}

/// Shared decoding context for one title.
pub struct Ctx<'a> {
    pub rom: &'a [u8],
    pub objs: &'a [Obj],
    pub groups: HashMap<&'a str, Vec<usize>>,
    /// Objects by signature, title-wide.
    pub by_sig: HashMap<&'a str, Vec<usize>>,
    pub opts: &'a Opts,
    pub sink: &'a Sink,
    /// Pairings found in the program code (`--pairing`).
    pub code: pair::CodePairs,
    models: Mutex<HashMap<usize, Arc<Option<ModelGlb>>>>,
}

impl<'a> Ctx<'a> {
    pub fn new(rom: &'a [u8], objs: &'a [Obj], opts: &'a Opts, sink: &'a Sink) -> Self {
        let mut groups: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut by_sig: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, o) in objs.iter().enumerate() {
            groups.entry(o.group.as_str()).or_default().push(i);
            by_sig.entry(o.sig.as_str()).or_default().push(i);
        }
        Self {
            rom,
            objs,
            groups,
            by_sig,
            opts,
            sink,
            code: pair::CodePairs::default(),
            models: Mutex::new(HashMap::new()),
        }
    }

    /// glTF export options: textures through the compressing PNG encoder at the
    /// output's PNG level.
    pub fn gltf_opts(&self) -> g3d::gltf::ExportOptions {
        g3d::gltf::ExportOptions::compressed(self.opts.png_level)
    }

    pub fn bytes(&self, i: usize) -> &[u8] {
        self.objs[i].content.bytes(self.rom)
    }

    pub fn group_of(&self, i: usize) -> &[usize] {
        self.groups
            .get(self.objs[i].group.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
}

pub(super) fn verify(
    out: &mut Outcome,
    ctx: &Ctx,
    original: &[u8],
    written: Result<Vec<u8>, String>,
) {
    if !ctx.opts.verify {
        return;
    }
    let written = match written {
        Ok(w) if ctx.opts.keep_written => {
            out.written = Some(w.clone());
            Ok(w)
        }
        other => other,
    };
    match written {
        Ok(w) if w == original => out.verified = Some(true),
        Ok(w) => {
            let first = w
                .iter()
                .zip(original)
                .position(|(a, b)| a != b)
                .unwrap_or(w.len().min(original.len()));
            out.verified = Some(false);
            out.verify_note = Some(format!(
                "re-encoded {} bytes vs {} stored; first difference at 0x{first:x}",
                w.len(),
                original.len()
            ));
        }
        Err(e) => {
            out.verified = Some(false);
            out.verify_note = Some(format!("re-encode failed: {e}"));
        }
    }
}

fn err<E: std::fmt::Display>(out: &mut Outcome, what: &str, e: E) {
    out.errors.push(format!("{what}: {e}"));
}

/// Decode object `i`.
pub fn decode(ctx: &Ctx, i: usize) -> Outcome {
    let o = &ctx.objs[i];
    let data = ctx.bytes(i);
    let sig = o.sig.as_str();
    if data.is_empty() {
        // Nothing to decode, whatever the name says.
        return Outcome {
            status: "unsupported",
            info: json!({"empty": true}),
            ..Default::default()
        };
    }
    // A NITRO-System signature on bytes without a NITRO file header (an engine file that
    // shares the four characters) goes to the generic decoders instead.
    let collision = nitro_signature(sig) && !nitro_byte_order(data);
    let sig = if collision { "" } else { sig };
    let mut out = match sig {
        _ if o.meta.get("cartridge").is_some() => cartridge(ctx, i),
        _ if header_only_cartridge(data) => cartridge_header(ctx, i, data),
        "BANNER" => banner(ctx, i, data),
        "NARC" => narc(ctx, data),
        "CONCAT" | "TBND" => concat(ctx, i),
        "ARCH" | "KAPH" | "XapA" | "LINK" | "RLE!" if engine_container_parses(data, sig) => {
            engine_container(ctx, i, data, sig)
        }
        "SDAT" => sdat(ctx, i, data),
        "NCLR" | "NCPR" => nclr(ctx, i, data),
        "NCGR" | "NCBR" => ncgr(ctx, i, data),
        "NSCR" => nscr(ctx, i, data),
        "NCER" => ncer(ctx, i, data),
        "NANR" => nanr(ctx, i, data),
        "NMCR" | "NMAR" | "NENR" => g2d_cell_json(ctx, i, data, sig),
        "NFTR" => nftr(ctx, i, data),
        "BMD0" => bmd0(ctx, i, data),
        "BTX0" => btx0(ctx, i, data),
        "BCA0" | "BTP0" | "BTA0" | "BMA0" | "BVA0" => g3d_anim(ctx, i, data),
        "SSEQ" => sseq(ctx, i, data),
        "SSAR" => ssar(ctx, i, data),
        "SBNK" => sbnk(ctx, i, data),
        "SWAR" => swar(ctx, i, data),
        "SWAV" => swav(ctx, i, data),
        "STRM" => strm(ctx, i, data),
        s if super::legacy::NC_SIGS.contains(&s) => super::legacy::nc(ctx, i, data),
        "BDL0" if super::nspace::is_model(data) => super::nspace::bdl0(ctx, i, data),
        s if super::onyx::OBJECT_SIGS.contains(&s)
            && (super::onyx::is_object(data) || super::onyx::is_truncated_object(data)) =>
        {
            super::onyx::object(ctx, i, data)
        }
        s if super::engine_gfx::claims(s, data) => super::engine_gfx::decode(ctx, i, data, s),
        _ => match o.ext.as_str() {
            "nbfp" | "nbfc" | "nbfs" => super::legacy::nbf(ctx, i, data),
            "ntft" | "ntfp" | "ntfi" => super::legacy::ntf(ctx, i, data),
            _ => (sig == super::onyx::SCENE_SIG)
                .then(|| super::onyx::scene(ctx, i, data))
                .flatten()
                .or_else(|| super::engine_gfx::nametex(ctx, i, data))
                .or_else(|| super::engine::engine(ctx, i, data))
                .or_else(|| super::legacy::media(ctx, i, data))
                .or_else(|| super::text::text(ctx, i, data))
                .or_else(|| {
                    (ndskit::nitro::looks_like_nitro(data) || super::legacy::is_cut_framed(data))
                        .then(|| super::legacy::framed(ctx, i, data))
                        .flatten()
                })
                .unwrap_or(Outcome {
                    status: "unsupported",
                    info: Value::Null,
                    pairing: Value::Null,
                    format: name_led(data).then(|| "name-led".to_string()),
                    ..Default::default()
                }),
        },
    };
    if !out.errors.is_empty() && out.status == "decoded" && out.exports.is_empty() {
        out.status = "error";
    }
    if collision {
        if !out.info.is_object() {
            out.info = json!({});
        }
        out.info["signature_collision"] =
            json!("the signature is not followed by a NITRO-System file header");
    }
    if !ctx.code.of(i).is_empty() {
        if !out.pairing.is_object() {
            out.pairing = json!({});
        }
        let used: Vec<(&str, Option<Value>)> =
            ["palette", "characters", "cells", "model", "models"]
                .iter()
                .map(|r| (*r, out.pairing.get(*r).filter(|v| !v.is_null()).cloned()))
                .collect();
        out.pairing["code"] = pair::code_notes(ctx, i, &used);
    }
    out
}

/// Signatures of NITRO-System binary files (the common 16-byte file header follows).
const NITRO_SIGS: [&str; 31] = [
    "NCLR", "NCPR", "NCGR", "NCBR", "NSCR", "NCER", "NANR", "NMCR", "NMAR", "NENR", "NFTR", "BMD0",
    "BTX0", "BCA0", "BTP0", "BTA0", "BMA0", "BVA0", "SSEQ", "SSAR", "SBNK", "SWAR", "SWAV", "STRM",
    "SDAT", "NARC", "NCCG", "NCCL", "NCSC", "NCOB", "NCMC",
];

fn nitro_signature(sig: &str) -> bool {
    NITRO_SIGS.contains(&sig)
}

/// True when the byte-order mark after the signature is one a NITRO-System file can
/// carry: the documented 0xFEFF, or the swapped and zero marks some shipped files store.
/// Any other value means the bytes are not a NITRO-System file header at all.
pub(super) fn nitro_byte_order(data: &[u8]) -> bool {
    use ndskit::nitro::{BYTE_ORDER_LITTLE, BYTE_ORDER_MARK_SWAPPED, BYTE_ORDER_MARK_ZERO};
    data.get(4..6)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .is_some_and(|m| {
            [
                BYTE_ORDER_LITTLE,
                BYTE_ORDER_MARK_SWAPPED,
                BYTE_ORDER_MARK_ZERO,
            ]
            .contains(&m)
        })
}

// ------------------------------------------------------------------ helpers

pub(super) fn png(ctx: &Ctx, out: &mut Outcome, rel: String, img: &Image) {
    match ctx.sink.png(&rel, img) {
        Ok(()) => out.exports.push(rel),
        Err(e) => out.errors.push(format!("write {rel}: {e}")),
    }
}

/// Write `data` without re-encoding embedded PNGs (glTF built with
/// [`Ctx::gltf_opts`] already has compressed textures).
pub(super) fn file_as_is(ctx: &Ctx, out: &mut Outcome, rel: String, data: &[u8]) {
    match ctx.sink.write(&rel, data) {
        Ok(()) => out.exports.push(rel),
        Err(e) => out.errors.push(format!("write {rel}: {e}")),
    }
}

pub(super) fn file(ctx: &Ctx, out: &mut Outcome, rel: String, data: &[u8]) {
    let packed;
    let data = if rel.ends_with(".glb") {
        packed = super::png::recompress_glb(data, ctx.opts.png_level);
        packed.as_deref().unwrap_or(data)
    } else {
        data
    };
    match ctx.sink.write(&rel, data) {
        Ok(()) => out.exports.push(rel),
        Err(e) => out.errors.push(format!("write {rel}: {e}")),
    }
}

pub(super) fn json_file(ctx: &Ctx, out: &mut Outcome, rel: String, v: &Value) {
    match serde_json::to_vec(v) {
        Ok(b) => file(ctx, out, rel, &b),
        Err(e) => out.errors.push(format!("json {rel}: {e}")),
    }
}

pub(super) fn ex(o: &Obj, suffix: &str) -> String {
    format!("export/{}{suffix}", o.key)
}

/// A grey ramp standing in for a missing palette.
fn grey(n: usize) -> Vec<u16> {
    (0..n)
        .map(|i| {
            let v = (i * 31 / (n - 1).max(1)) as u16;
            v | v << 5 | v << 10
        })
        .collect()
}

fn blit(dst: &mut Image, src: &Image, x: u32, y: u32) {
    for row in 0..src.height {
        let dy = y + row;
        if dy >= dst.height {
            break;
        }
        let w = src.width.min(dst.width.saturating_sub(x)) as usize;
        let s = (row * src.width) as usize * 4;
        let d = ((dy * dst.width + x) as usize) * 4;
        dst.rgba[d..d + w * 4].copy_from_slice(&src.rgba[s..s + w * 4]);
    }
}

/// Lay out images left to right, wrapping at `max_w`; returns the atlas and each
/// image's `(x, y)`.
pub(super) fn atlas(images: &[&Image], max_w: u32, pad: u32) -> Option<(Image, Vec<(u32, u32)>)> {
    let (mut x, mut y, mut row_h, mut w) = (0u32, 0u32, 0u32, 0u32);
    let mut pos = Vec::with_capacity(images.len());
    for im in images {
        if x > 0 && x + im.width > max_w {
            x = 0;
            y += row_h + pad;
            row_h = 0;
        }
        pos.push((x, y));
        x += im.width + pad;
        w = w.max(x);
        row_h = row_h.max(im.height);
    }
    let h = y + row_h;
    if w == 0 || h == 0 || (w as u64) * (h as u64) > 64 << 20 {
        return None;
    }
    let mut a = Image {
        width: w,
        height: h,
        rgba: vec![0; (w * h * 4) as usize],
    };
    for (im, &(x, y)) in images.iter().zip(&pos) {
        blit(&mut a, im, x, y);
    }
    Some((a, pos))
}

// ------------------------------------------------------------------ containers

fn banner(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-banner");
    match ndskit::banner::Banner::parse(data) {
        Ok(b) => {
            let dir = ex(&ctx.objs[i], "");
            match ctx.sink.dir(&dir) {
                Ok(abs) => match b.export(&abs) {
                    Ok(files) => {
                        for f in files {
                            if let Some(n) = f.file_name() {
                                out.exports.push(format!("{dir}/{}", n.to_string_lossy()));
                            }
                            ctx.sink.count_file(&f);
                        }
                    }
                    Err(e) => err(&mut out, "banner export", e),
                },
                Err(e) => err(&mut out, "banner dir", e),
            }
            out.info = json!({"crc_ok": b.verify().is_ok()});
            verify(&mut out, ctx, data, b.to_bytes().map_err(|e| e.to_string()));
        }
        Err(e) => err(&mut out, "banner", e),
    }
    out
}

/// A cartridge image inside a file (download-play child): its files are their own rows.
fn cartridge(ctx: &Ctx, i: usize) -> Outcome {
    let mut out = Outcome::new("nds-rom");
    out.status = "container";
    let members = ctx.objs.iter().filter(|o| o.parent == Some(i)).count();
    let mut info = ctx.objs[i].meta["cartridge"].clone();
    info["members"] = json!(members);
    out.info = info;
    out
}

/// Bytes past which a cartridge header's fields are read (`CARDRomHeader` through the
/// header checksum).
const CARTRIDGE_HEADER_LEN: usize = 0x160;

/// A cartridge header with no cartridge image behind it: a header template, or a
/// download-play child image cut short inside its header (a program registers such a
/// file as a child image by path; the image is the documented cartridge layout). The
/// header must name itself (printable title, upper-case alphanumeric game and maker
/// codes, a unit code of at most 3) and place the ARM9 program in main memory. Whole
/// child images are walked as cartridges before this is asked.
fn header_only_cartridge(data: &[u8]) -> bool {
    let code = |b: &[u8]| {
        b.iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    };
    let u32_at = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().unwrap());
    let main = |a: u32| (0x0200_0000..0x0240_0000).contains(&a);
    data.len() >= 0x30
        && (0x20..0x7F).contains(&data[0])
        && data[..0x0C]
            .iter()
            .all(|&c| c == 0 || (0x20..0x7F).contains(&c))
        && code(&data[0x0C..0x10])
        && code(&data[0x10..0x12])
        && data[0x12] <= 3
        && main(u32_at(0x24))
        && main(u32_at(0x28))
}

/// The header facts of a [`header_only_cartridge`]: the fields that lie inside the
/// bytes, and the checksums when the header is complete. There is no image to walk.
fn cartridge_header(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-rom");
    let mut b = data[..data.len().min(CARTRIDGE_HEADER_LEN)].to_vec();
    b.resize(CARTRIDGE_HEADER_LEN, 0);
    let h = match ndskit::rom::Header::parse(&b) {
        Ok(h) => h,
        Err(e) => {
            err(&mut out, "cartridge header", e);
            return out;
        }
    };
    let has = |end: usize| data.len() >= end;
    let bin = |x: &ndskit::rom::Binary| {
        json!({"rom_offset": x.rom_offset, "entry": x.entry, "ram_address": x.ram_address,
               "size": x.size})
    };
    let mut v = json!({"kind": "cartridge-header", "length": data.len(),
                       "complete": has(CARTRIDGE_HEADER_LEN), "title": h.title,
                       "game_code": h.game_code, "maker_code": h.maker_code,
                       "unit_code": h.unit_code});
    if has(0x1F) {
        v["revision"] = json!(h.revision);
    }
    v["arm9"] = bin(&h.arm9);
    if has(0x40) {
        v["arm7"] = bin(&h.arm7);
    }
    if has(CARTRIDGE_HEADER_LEN) {
        v["header_crc16_ok"] = json!(h.header_crc16_ok);
        v["logo_crc16_ok"] = json!(h.logo_crc16_ok);
        v["banner_offset"] = json!(h.banner_offset);
        v["image_after_header"] = json!(data[CARTRIDGE_HEADER_LEN..].iter().any(|&c| c != 0));
    }
    out.info = v.clone();
    json_file(ctx, &mut out, ex(&ctx.objs[i], ".header.json"), &v);
    out
}

/// Back-to-back NITRO-System files: the members are their own rows.
fn concat(ctx: &Ctx, i: usize) -> Outcome {
    let mut out = Outcome::new("ndskit");
    out.status = "container";
    let members = ctx.objs.iter().filter(|o| o.parent == Some(i)).count();
    out.info = json!({"members": members});
    out
}

/// Whether `data` parses as the engine container its signature names (bytes that merely
/// start with the magic go to the generic decoders).
fn engine_container_parses(data: &[u8], sig: &str) -> bool {
    use ndskit::{engine_archive as ea, engine_codec as ec};
    match sig {
        "ARCH" => ea::arch::Arch::parse(data).is_ok(),
        "KAPH" => ea::kaph::Kaph::parse(data).is_ok(),
        "XapA" => ea::xapa::Xapa::parse(data).is_ok(),
        "LINK" => ea::link::Link::parse(data).is_ok(),
        "RLE!" => ec::rle::RleFile::parse(data).is_ok(),
        _ => false,
    }
}

/// Engine archives (`nds-engine-archive`) and multi-block `RLE!` files: the members are
/// their own rows; the archive is re-written to check the layout reading.
fn engine_container(ctx: &Ctx, i: usize, data: &[u8], sig: &str) -> Outcome {
    use ndskit::{engine_archive as ea, engine_codec as ec};
    let (crate_name, info, bytes) = match sig {
        "ARCH" => {
            let a = ea::arch::Arch::parse(data);
            let a = a.expect("checked by engine_container_parses");
            (
                "nds-engine-archive",
                json!({"layout": a.layout()}),
                a.to_bytes(),
            )
        }
        "KAPH" => {
            let a = ea::kaph::Kaph::parse(data).expect("checked by engine_container_parses");
            (
                "nds-engine-archive",
                json!({"layout": a.layout()}),
                a.to_bytes(),
            )
        }
        "LINK" => {
            let a = ea::link::Link::parse(data).expect("checked by engine_container_parses");
            (
                "nds-engine-archive",
                json!({"layout": a.layout(), "members": a.entries.len(), "block_size": a.block_size}),
                a.to_bytes(),
            )
        }
        "XapA" => {
            let a = ea::xapa::Xapa::parse(data).expect("checked by engine_container_parses");
            (
                "nds-engine-archive",
                json!({"named": a.named}),
                a.to_bytes(),
            )
        }
        _ => {
            let f = ec::rle::RleFile::parse(data).expect("checked by engine_container_parses");
            (
                "nds-engine-codec",
                json!({"blocks": f.blocks.len()}),
                f.to_bytes(),
            )
        }
    };
    let mut out = Outcome::new(crate_name);
    out.status = "container";
    let mut info = info;
    info["members"] = json!(ctx.objs.iter().filter(|o| o.parent == Some(i)).count());
    out.info = info;
    verify(&mut out, ctx, data, Ok::<_, String>(bytes));
    out
}

fn narc(ctx: &Ctx, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-narc");
    out.status = "container";
    match ndskit::narc::Narc::parse(data) {
        Ok(n) => {
            out.info = json!({"members": n.len(), "named": n.has_names()});
            verify(&mut out, ctx, data, n.to_bytes().map_err(|e| e.to_string()));
        }
        Err(e) => {
            err(&mut out, "NARC", e);
            out.status = "error";
        }
    }
    out
}

fn sdat(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-snd");
    out.status = "container";
    match snd::Sdat::parse(data) {
        Ok(s) => {
            out.info = json!({"files": s.files.len()});
            if s.symbols_raw.is_some() {
                out.info["symbols"] = json!("unresolvable; SYMB kept verbatim");
            }
            json_file(ctx, &mut out, ex(&ctx.objs[i], ".sdat.json"), &s.to_json());
            verify(&mut out, ctx, data, s.to_bytes().map_err(|e| e.to_string()));
        }
        Err(e) => {
            err(&mut out, "SDAT", e);
            out.status = "error";
        }
    }
    out
}

// ------------------------------------------------------------------ 2D

/// Parse strictly, then once more with the format crate's documented framing variants
/// (`lenient`). The flag is true when only the second reading succeeded. When neither
/// does, the strict error is returned, with the relaxed reading's error appended when it
/// failed differently (so a variant that was recognised but then stopped elsewhere shows).
fn strict_then<T, E: std::fmt::Display>(
    parse: impl Fn(&g2d::ParseOptions) -> Result<T, E>,
    lenient: g2d::ParseOptions,
) -> Result<(T, bool), Failed<E>> {
    match parse(&g2d::ParseOptions::strict()) {
        Ok(v) => Ok((v, false)),
        Err(e) => match parse(&lenient) {
            Ok(v) => Ok((v, true)),
            Err(l) => Err(Failed {
                strict: e,
                relaxed: l.to_string(),
            }),
        },
    }
}

/// Both readings of [`strict_then`] failed.
pub(super) struct Failed<E> {
    strict: E,
    relaxed: String,
}

impl<E: std::fmt::Display> std::fmt::Display for Failed<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = self.strict.to_string();
        if s == self.relaxed {
            f.write_str(&s)
        } else {
            write!(f, "{s} (relaxed reading: {})", self.relaxed)
        }
    }
}

fn parse_palette(d: &[u8]) -> Result<(PaletteFile, bool), Failed<g2d::G2dError>> {
    strict_then(|o| PaletteFile::parse_with(d, o), g2d::lenient_options())
}

fn parse_chars(d: &[u8]) -> Result<(CharacterFile, bool), Failed<g2d::G2dError>> {
    strict_then(|o| CharacterFile::parse_with(d, o), g2d::lenient_options())
}

fn parse_screen(d: &[u8]) -> Result<(ScreenFile, bool), Failed<g2d::G2dError>> {
    strict_then(|o| ScreenFile::parse_with(d, o), g2d::lenient_options())
}

fn parse_ncer(d: &[u8]) -> Result<(g2d_cell::Ncer, bool), Failed<g2d_cell::Error>> {
    strict_then(
        |o| g2d_cell::parse_ncer_with(d, o),
        g2d_cell::lenient_options(),
    )
}

/// The framing variants a G2D image file was read with (empty for the documented rule).
fn frame_variants(f: &g2d::Frame) -> Vec<String> {
    let mut v = Vec::new();
    if f.byte_order != ndskit::nitro::BYTE_ORDER_LITTLE {
        v.push(format!("byte-order:{:04x}", f.byte_order));
    }
    if f.missing_blocks > 0 {
        v.push(format!("missing-blocks:{}", f.missing_blocks));
    }
    if let Some(n) = f.declared_file_size {
        v.push(format!("declared-file-size:{n}"));
    }
    if let Some(o) = f.overrun {
        v.push(format!("declared-block-size:{}", o.block_size));
    }
    v
}

/// The framing variants a cell file was read with.
fn cell_variants<B>(f: &g2d_cell::G2dFile<B>) -> Vec<String> {
    use ndskit::nitro::BlockSizes;
    let mut v = Vec::new();
    if f.byte_order != ndskit::nitro::BYTE_ORDER_LITTLE {
        v.push(format!("byte-order:{:04x}", f.byte_order));
    }
    if f.version == g2d_cell::EARLY_VERSION {
        v.push(format!("version:{:04x}", f.version));
    }
    if f.missing_blocks > 0 {
        v.push(format!("missing-blocks:{}", f.missing_blocks));
    }
    match f.block_sizes {
        BlockSizes::IncludeHeader => {}
        BlockSizes::ExcludeHeader => v.push("block-sizes:exclude-header".into()),
        BlockSizes::FileSizeExcludesHeaders => v.push("file-size:exclude-block-headers".into()),
        BlockSizes::Unset => v.push("sizes:unset".into()),
    }
    v
}

/// Record the framing variants in the row's info.
fn note_variants(out: &mut Outcome, variants: Vec<String>) {
    if variants.is_empty() {
        return;
    }
    if !out.info.is_object() {
        out.info = json!({});
    }
    out.info["framing_variants"] = json!(variants);
}

fn nclr(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-g2d");
    match parse_palette(data) {
        Ok((p, _)) => {
            let colors = p.expanded_colors();
            let pd = p.palette();
            out.info = json!({
                "colors": colors.len(), "format": format!("{:?}", pd.format),
                "extended": pd.is_extended(), "compressed": p.compress_info().is_some(),
            });
            match g2d::palette_swatch(&colors, 8) {
                Ok(img) => png(ctx, &mut out, ex(&ctx.objs[i], ".palette.png"), &img),
                Err(e) => err(&mut out, "swatch", e),
            }
            verify(&mut out, ctx, data, Ok(p.to_bytes()));
            note_variants(&mut out, frame_variants(&p.frame));
        }
        Err(e) => err(&mut out, "NCLR", e),
    }
    out
}

/// The palette for `i`: a paired NCLR (or `nbfp` for headerless data), or the code
/// pairing's palette where [`pair::code_override`] says so.
fn palette_for(ctx: &Ctx, i: usize, sigs: &[&str]) -> Option<(Vec<u16>, PaletteFileOrRaw, Pick)> {
    let load = |pick: Pick| -> Option<(Vec<u16>, PaletteFileOrRaw, Pick)> {
        let d = ctx.bytes(pick.idx);
        if ctx.objs[pick.idx].sig == "NCLR" || ctx.objs[pick.idx].sig == "NCPR" {
            parse_palette(d).ok().map(|(p, _)| {
                (
                    p.expanded_colors(),
                    PaletteFileOrRaw::File(Box::new(p)),
                    pick,
                )
            })
        } else {
            let c: Vec<u16> = d
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect();
            Some((c, PaletteFileOrRaw::Raw, pick))
        }
    };
    let name = pair::rank_best(ctx, i, sigs).into_iter().find_map(load);
    if let Some((p, how)) = pair::code_override(ctx, i, "palette", name.as_ref().map(|n| n.2)) {
        if sigs.contains(&ctx.objs[p[0]].sig.as_str()) {
            if let Some(c) = load(Pick { idx: p[0], how }) {
                return Some(c);
            }
        }
    }
    name
}

enum PaletteFileOrRaw {
    File(Box<PaletteFile>),
    Raw,
}

fn ncgr(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-g2d");
    let cf = match parse_chars(data) {
        Ok((c, _)) => c,
        Err(e) => {
            err(&mut out, "NCGR", e);
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(cf.to_bytes()));
    let chars = cf.characters();
    out.info = json!({
        "bpp": match chars.bpp() { Bpp::Four => 4, Bpp::Eight => 8 },
        "chars": chars.char_count(), "size_in_chars": chars.size_in_chars(),
        "mapping_1d": chars.mapping.is_1d(), "vram_transfer": chars.is_vram_transfer(),
        "compressed_set": chars.is_compressed_set(), "pixel_format": format!("{:?}", chars.pixel_format),
    });
    let mut variants = frame_variants(&cf.frame);
    if chars.sheet_exceeds_data() {
        variants.push("sheet-exceeds-data".into());
    }
    note_variants(&mut out, variants);
    sheet(ctx, &mut out, i, chars, &["NCLR", "NCPR"]);
    out
}

pub(super) fn sheet(
    ctx: &Ctx,
    out: &mut Outcome,
    i: usize,
    chars: &CharacterData,
    pal_sigs: &[&str],
) {
    let pal = palette_for(ctx, i, pal_sigs);
    let n = match chars.bpp() {
        Bpp::Four => 16,
        Bpp::Eight => 256,
    };
    let colors = pal.as_ref().map(|p| p.0.clone()).unwrap_or_else(|| grey(n));
    out.pairing = json!({
        "palette": pal.as_ref().map(|p| p.2.json(ctx)),
        "confidence": pal.as_ref().map(|p| p.2.confidence()).unwrap_or("none"),
    });
    match g2d::render_character_sheet(chars, &colors, SheetOptions::default()) {
        Ok(r) => png(ctx, out, ex(&ctx.objs[i], ".sheet.png"), &r.image),
        Err(e) => err(out, "sheet", e),
    }
}

/// What a screen needs from its character data (for skipping incompatible candidates and
/// for the title-wide fit).
#[derive(Clone, Copy)]
struct CharNeed {
    bpp: Bpp,
    /// Characters the screen names (highest name + 1).
    chars: usize,
}

/// Bit depth and character count from a character file's `CHAR` header, without parsing
/// the whole file.
fn peek_chars(d: &[u8]) -> Option<(Bpp, usize)> {
    let hs = u16::from_le_bytes(d.get(12..14)?.try_into().ok()?) as usize;
    let b = d.get(hs..hs + 32)?;
    if &b[..4] != b"RAHC" {
        return None;
    }
    let bpp = match u32::from_le_bytes(b[12..16].try_into().ok()?) {
        3 => Bpp::Four,
        1 | 4 | 6 => Bpp::Eight,
        _ => return None,
    };
    let size = u32::from_le_bytes(b[24..28].try_into().ok()?) as usize;
    Some((bpp, size / bpp.char_bytes()))
}

fn load_chars(ctx: &Ctx, j: usize) -> Option<CharacterData> {
    let d = ctx.bytes(j);
    if ctx.objs[j].sig == "RGCA" {
        super::engine_gfx::rgca_chars(d)
    } else if ctx.objs[j].sig.starts_with("NC") {
        parse_chars(d).ok().map(|(c, _)| c.characters().clone())
    } else {
        Some(CharacterData::new_1d(
            Bpp::Four,
            Mapping::Char1d32k,
            d.to_vec(),
        ))
    }
}

/// Character data paired with `i`: same-name candidates when there are any, otherwise
/// the nearest few, choosing the one that leaves the fewest characters missing
/// (`missing` scores a candidate). With a `need`, candidates of the wrong bit depth are
/// skipped and, when no candidate fits exactly, a title-wide fit is tried. Returns the
/// data, the pick and its missing count.
fn chars_for(
    ctx: &Ctx,
    i: usize,
    sigs: &[&str],
    need: Option<CharNeed>,
    mut missing: impl FnMut(&CharacterData) -> usize,
) -> Option<(CharacterData, Pick, usize)> {
    let ranked = pair::rank_best(ctx, i, sigs);
    let named: Vec<Pick> = ranked
        .iter()
        .filter(|p| p.how == "basename" || p.how == "title-basename")
        .copied()
        .collect();
    // Same-name candidates are trusted on their name (some screens declare a color mode
    // their character data does not match); others must have the needed bit depth.
    let by_name = !named.is_empty();
    let pool: Vec<Pick> = if by_name {
        named
    } else {
        ranked.into_iter().take(6).collect()
    };
    let many = pool.len() > 1;
    let tried: Vec<usize> = pool.iter().map(|p| p.idx).collect();
    let mut best: Option<(usize, CharacterData, Pick)> = None;
    for pick in pool {
        let Some(chars) = load_chars(ctx, pick.idx) else {
            continue;
        };
        if !by_name && need.is_some_and(|n| n.bpp != chars.bpp()) {
            continue;
        }
        let m = missing(&chars);
        if best.as_ref().is_none_or(|b| m < b.0) {
            best = Some((m, chars, pick));
        }
        if m == 0 {
            break;
        }
    }
    // Same-name candidates are never replaced by a fit found elsewhere.
    if let Some(n) = need.filter(|_| !by_name && best.as_ref().is_none_or(|b| b.0 > 0)) {
        if let Some(fit) = title_fit(ctx, i, sigs, n, &tried, &mut missing) {
            best = Some(fit);
        } else if best.as_ref().is_none_or(|b| b.2.confidence() == "low") {
            if let Some(fit) = group_fit(ctx, i, sigs, n, &mut missing) {
                best = Some(fit);
            }
        }
    }
    if let Some((m, _, p)) = best.as_mut() {
        if many && p.how == "nearest" {
            p.how = "best-fit";
        }
        let _ = m;
    }
    let name = best.as_ref().map(|b| b.2);
    if let Some((p, how)) = pair::code_override(ctx, i, "characters", name) {
        if sigs.contains(&ctx.objs[p[0]].sig.as_str()) {
            if let Some(chars) = load_chars(ctx, p[0]) {
                let m = missing(&chars);
                match &best {
                    Some((0, _, _)) if m > 0 => pair::code_veto(
                        ctx,
                        i,
                        "characters",
                        format!("leaves {m} characters missing; the name pick leaves none"),
                    ),
                    _ => best = Some((m, chars, Pick { idx: p[0], how })),
                }
            }
        }
    }
    best.map(|(m, c, p)| (c, p, m))
}

/// Title-wide character files of the needed bit depth whose character count is exactly
/// what the screen names (the highest name + 1: a converter that writes one character
/// file per screen stores just the characters it uses), nearest by shared directory
/// names first; the first that leaves no character missing.
fn title_fit(
    ctx: &Ctx,
    i: usize,
    sigs: &[&str],
    need: CharNeed,
    tried: &[usize],
    missing: &mut impl FnMut(&CharacterData) -> usize,
) -> Option<(usize, CharacterData, Pick)> {
    let me = &ctx.objs[i].path;
    let mut cands: Vec<(usize, usize)> = sigs
        .iter()
        .filter(|s| s.starts_with("NC"))
        .flat_map(|s| ctx.by_sig.get(s).map(Vec::as_slice).unwrap_or(&[]))
        .copied()
        .filter(|j| *j != i && !tried.contains(j))
        .filter_map(|j| {
            let (bpp, n) = peek_chars(ctx.bytes(j))?;
            (bpp == need.bpp && n == need.chars)
                .then(|| (usize::MAX - pair::shared_dirs(me, &ctx.objs[j].path), j))
        })
        .collect();
    cands.sort_unstable();
    for (_, j) in cands.into_iter().take(8) {
        let Some(chars) = load_chars(ctx, j) else {
            continue;
        };
        if chars.bpp() == need.bpp && missing(&chars) == 0 {
            return Some((
                0,
                chars,
                Pick {
                    idx: j,
                    how: "title-fit",
                },
            ));
        }
    }
    None
}

/// Character files in the screen's group of the needed bit depth whose names share the
/// most leading tokens with the screen's (an engine that names a screen family `<n>s<k>`
/// and its character base `<n>c0` keeps them side by side, but not next to each other in
/// file order); the one that leaves no character missing, when exactly one does.
fn group_fit(
    ctx: &Ctx,
    i: usize,
    sigs: &[&str],
    need: CharNeed,
    missing: &mut impl FnMut(&CharacterData) -> usize,
) -> Option<(usize, CharacterData, Pick)> {
    let my_stem = pair::stem(&ctx.objs[i].name);
    let cands: Vec<(usize, usize)> = ctx
        .group_of(i)
        .iter()
        .copied()
        .filter(|&j| j != i && sigs.contains(&ctx.objs[j].sig.as_str()))
        .filter(|&j| ctx.objs[j].sig.starts_with("NC"))
        .filter_map(|j| {
            let (bpp, _) = peek_chars(ctx.bytes(j))?;
            let k = pair::shared_tokens(&pair::stem(&ctx.objs[j].name), &my_stem);
            (bpp == need.bpp && k > 0).then_some((k, j))
        })
        .collect();
    let top = cands.iter().map(|c| c.0).max()?;
    let mut fit = None;
    for &(_, j) in cands.iter().filter(|c| c.0 == top) {
        // A character file holding fewer characters than the screen names cannot fit.
        if peek_chars(ctx.bytes(j)).is_some_and(|(_, n)| n < need.chars) {
            continue;
        }
        let Some(chars) = load_chars(ctx, j) else {
            continue;
        };
        if chars.bpp() == need.bpp && missing(&chars) == 0 {
            if fit.is_some() {
                return None; // ambiguous
            }
            fit = Some((j, chars));
        }
    }
    fit.map(|(j, chars)| {
        (
            0,
            chars,
            Pick {
                idx: j,
                how: "group-fit",
            },
        )
    })
}

fn nscr(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-g2d");
    let sf = match parse_screen(data) {
        Ok((s, _)) => s,
        Err(e) => {
            err(&mut out, "NSCR", e);
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(sf.to_bytes()));
    let s = sf.screen();
    out.info = json!({
        "width": s.width, "height": s.height, "format": format!("{:?}", s.format),
        "color_mode": format!("{:?}", s.color_mode),
    });
    note_variants(&mut out, frame_variants(&sf.frame));
    compose(ctx, &mut out, i, s, &["NCGR", "NCBR"], &["NCLR", "NCPR"]);
    out
}

fn compose(
    ctx: &Ctx,
    out: &mut Outcome,
    i: usize,
    s: &ScreenData,
    char_sigs: &[&str],
    pal_sigs: &[&str],
) {
    let pal = palette_for(ctx, i, pal_sigs);
    let colors = pal
        .as_ref()
        .map(|p| p.0.clone())
        .unwrap_or_else(|| grey(256));
    let need = CharNeed {
        bpp: match (s.format, s.color_mode) {
            (g2d::ScreenFormat::Text, g2d::ColorMode::Color16x16) => Bpp::Four,
            _ => Bpp::Eight,
        },
        chars: s
            .entries()
            .iter()
            .map(|e| e.char_name as usize + 1)
            .max()
            .unwrap_or(0),
    };
    let mut chars = if s.format.is_character_based() {
        chars_for(ctx, i, char_sigs, Some(need), |c| {
            g2d::render_screen(s, Some(c), &colors, PaletteOptions::default())
                .map(|r| r.missing_chars)
                .unwrap_or(usize::MAX)
        })
    } else {
        None
    };
    // A guessed pairing that leaves characters missing is not rendered: it is recorded
    // as rejected instead.
    let mut rejected = Value::Null;
    if let Some((_, pick, m)) = &chars {
        if *m > 0 && pick.confidence() == "low" {
            rejected = json!({"characters": pick.json(ctx), "missing_chars": m});
            chars = None;
        }
    }
    let conf = pair::combine(&[
        chars.as_ref().map(|c| c.1.confidence()),
        pal.as_ref().map(|p| p.2.confidence()),
    ]);
    let mut pairing = json!({
        "characters": chars.as_ref().map(|c| c.1.json(ctx)),
        "palette": pal.as_ref().map(|p| p.2.json(ctx)),
        "confidence": if s.format.is_character_based() || pal.is_some() { conf } else { "none" },
    });
    if s.format.is_character_based() && chars.is_none() {
        pairing["confidence"] = json!("none");
        pairing["needs"] =
            json!({"bpp": match need.bpp { Bpp::Four => 4, Bpp::Eight => 8 }, "chars": need.chars});
        let msg = if rejected.is_null() {
            "no character data to compose the screen"
        } else {
            "no character data fits the screen"
        };
        pairing["rejected"] = rejected;
        pairing["unresolved"] = json!(msg);
        out.pairing = pairing;
        // The screen itself is read and verified; without character data it is exported
        // as its map (every stored entry), not as a composed image.
        let map = json!({
            "width": s.width, "height": s.height, "format": format!("{:?}", s.format),
            "color_mode": format!("{:?}", s.color_mode), "chars_named": need.chars,
            "entries": s.entries().iter().map(|e| e.to_u16()).collect::<Vec<_>>(),
        });
        json_file(ctx, out, ex(&ctx.objs[i], ".screen.json"), &map);
        if out.info.is_object() {
            out.info["composed"] = json!(false);
        }
        return;
    }
    match g2d::render_screen(
        s,
        chars.as_ref().map(|c| &c.0),
        &colors,
        PaletteOptions::default(),
    ) {
        Ok(r) => {
            pairing["missing_chars"] = json!(r.missing_chars);
            pairing["missing_colors"] = json!(r.missing_colors);
            if let Some((c, _, _)) = &chars {
                pairing["needs"] = json!({"bpp": match need.bpp { Bpp::Four => 4, Bpp::Eight => 8 }, "chars": need.chars});
                pairing["char_count"] = json!(c.char_count());
            }
            png(ctx, out, ex(&ctx.objs[i], ".screen.png"), &r.image);
        }
        Err(e) => err(out, "screen", e),
    }
    out.pairing = pairing;
}

/// Character and palette data for a cell bank.
fn cell_gfx(
    ctx: &Ctx,
    i: usize,
    bank: &g2d_cell::CellBank,
) -> Option<(CharacterData, PaletteFile, Value)> {
    let pal = palette_for(ctx, i, &["NCLR"])?;
    let PaletteFileOrRaw::File(pf) = pal.1 else {
        return None;
    };
    let pf = *pf;
    let (chars, cpick, _) = chars_for(ctx, i, &["NCGR", "NCBR", "RGCA"], None, |c| {
        let gfx = cell_render::Graphics {
            chars: c,
            palette: pf.palette(),
        };
        (0..bank.cells.len().min(64))
            .filter_map(|k| cell_render::render_cell(bank, k, &gfx))
            .map(|r| r.missing_chars)
            .sum()
    })?;
    let pairing = json!({
        "characters": cpick.json(ctx), "palette": pal.2.json(ctx),
        "confidence": pair::combine(&[Some(cpick.confidence()), Some(pal.2.confidence())]),
    });
    Some((chars, pf, pairing))
}

fn ncer(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-g2d-cell");
    let f = match parse_ncer(data) {
        Ok((f, _)) => f,
        Err(e) => {
            err(&mut out, "NCER", e);
            return out;
        }
    };
    verify(&mut out, ctx, data, f.to_bytes().map_err(|e| e.to_string()));
    let o = &ctx.objs[i];
    json_file(
        ctx,
        &mut out,
        ex(o, ".ncer.json"),
        &g2d_cell::json::ncer_json(&f),
    );
    out.info = json!({"cells": f.bank.cells.len()});
    note_variants(&mut out, cell_variants(&f));
    let Some((chars, pf, pairing)) = cell_gfx(ctx, i, &f.bank) else {
        out.pairing = json!({"confidence": "none"});
        return out;
    };
    out.pairing = pairing;
    let gfx = cell_render::Graphics {
        chars: &chars,
        palette: pf.palette(),
    };
    let rendered: Vec<(usize, cell_render::Rendered)> = (0..f.bank.cells.len())
        .filter_map(|k| cell_render::render_cell(&f.bank, k, &gfx).map(|r| (k, r)))
        .collect();
    let imgs: Vec<&Image> = rendered.iter().map(|(_, r)| &r.image).collect();
    if let Some((a, pos)) = atlas(&imgs, 1024, 2) {
        png(ctx, &mut out, ex(o, ".cells.png"), &a);
        let index: Vec<Value> = rendered
            .iter()
            .zip(&pos)
            .map(|((k, r), (x, y))| {
                json!({"cell": k, "x": x, "y": y, "w": r.image.width, "h": r.image.height,
                       "origin": [r.origin.0, r.origin.1], "missing_chars": r.missing_chars})
            })
            .collect();
        json_file(
            ctx,
            &mut out,
            ex(o, ".cells.json"),
            &json!({"atlas": ex(o, ".cells.png"), "cells": index}),
        );
    } else if !rendered.is_empty() {
        out.errors.push("cell atlas too large".into());
    }
    out
}

fn nanr(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-g2d-cell");
    let f = match strict_then(
        |o| g2d_cell::parse_nanr_with(data, o),
        g2d_cell::lenient_options(),
    ) {
        Ok((f, _)) => f,
        Err(e) => {
            err(&mut out, "NANR", e);
            return out;
        }
    };
    verify(&mut out, ctx, data, f.to_bytes().map_err(|e| e.to_string()));
    let o = &ctx.objs[i];
    json_file(
        ctx,
        &mut out,
        ex(o, ".nanr.json"),
        &g2d_cell::json::nanr_json(&f),
    );
    out.info = json!({"sequences": f.bank.sequences.len()});
    note_variants(&mut out, cell_variants(&f));
    // The cell bank this animation plays.
    let mut ncer = None;
    for pick in pair::rank(ctx, i, &["NCER"]) {
        if let Ok((c, _)) = parse_ncer(ctx.bytes(pick.idx)) {
            ncer = Some((c, pick, pick.idx));
            break;
        }
    }
    let name_how = ncer.as_ref().map(|n: &(g2d_cell::Ncer, Pick, usize)| n.1);
    if let Some((p, how)) = pair::code_override(ctx, i, "cells", name_how) {
        if let Ok((c, _)) = parse_ncer(ctx.bytes(p[0])) {
            ncer = Some((c, Pick { idx: p[0], how }, p[0]));
        }
    }
    let Some((cells, cpick, ci)) = ncer else {
        out.pairing = json!({"cells": null, "confidence": "none"});
        return out;
    };
    let Some((chars, pf, gp)) = cell_gfx(ctx, ci, &cells.bank) else {
        out.pairing = json!({"cells": cpick.json(ctx), "confidence": "none"});
        return out;
    };
    out.pairing = json!({
        "cells": cpick.json(ctx), "graphics": gp,
        "confidence": pair::combine(&[Some(cpick.confidence()), gp["confidence"].as_str()]),
    });
    let gfx = cell_render::Graphics {
        chars: &chars,
        palette: pf.palette(),
    };
    let mut frames: Vec<(usize, usize, u16, Image)> = Vec::new();
    for (si, seq) in f.bank.sequences.iter().enumerate() {
        let Some(ext) = cell_render::sequence_extent(&cells.bank, seq) else {
            continue;
        };
        for (fi, fr) in seq.frames.iter().enumerate() {
            if let Some(r) = cell_render::render_anim_frame(&cells.bank, seq, fi, ext, &gfx) {
                frames.push((si, fi, fr.frames, r.image));
            }
        }
    }
    // One atlas row per sequence (wrapping when long); rows are packed into as many
    // atlases as needed to keep each under the pixel cap.
    let mut rows: Vec<(usize, Image, Vec<Value>)> = Vec::new();
    let mut k = 0;
    while k < frames.len() {
        let si = frames[k].0;
        let end = frames[k..]
            .iter()
            .position(|f| f.0 != si)
            .map_or(frames.len(), |p| k + p);
        let imgs: Vec<&Image> = frames[k..end].iter().map(|f| &f.3).collect();
        if let Some((row, pos)) = atlas(&imgs, 4096, 1) {
            let fr: Vec<Value> = frames[k..end]
                .iter()
                .zip(&pos)
                .map(|(f, (x, yy))| {
                    json!({"frame": f.1, "duration": f.2, "x": x, "y": yy,
                           "w": f.3.width, "h": f.3.height})
                })
                .collect();
            rows.push((si, row, fr));
        }
        k = end;
    }
    let mut sheets: Vec<Vec<usize>> = Vec::new();
    let (mut cur, mut cur_w, mut cur_h) = (Vec::new(), 0u64, 0u64);
    let mut oversized = 0;
    for (ri, (_, row, _)) in rows.iter().enumerate() {
        let (w, h) = (row.width as u64, row.height as u64 + 2);
        if w * h > MAX_ATLAS_PX {
            oversized += 1;
            continue;
        }
        if !cur.is_empty() && cur_w.max(w) * (cur_h + h) > MAX_ATLAS_PX {
            sheets.push(std::mem::take(&mut cur));
            (cur_w, cur_h) = (0, 0);
        }
        cur.push(ri);
        cur_w = cur_w.max(w);
        cur_h += h;
    }
    if !cur.is_empty() {
        sheets.push(cur);
    }
    let mut index = Vec::new();
    let mut atlases = Vec::new();
    for (n, sheet) in sheets.iter().enumerate() {
        let name = if n == 0 {
            ex(o, ".frames.png")
        } else {
            ex(o, &format!(".frames.{n}.png"))
        };
        let w = sheet.iter().map(|&r| rows[r].1.width).max().unwrap_or(0);
        let total_h: u32 = sheet.iter().map(|&r| rows[r].1.height + 2).sum();
        let mut a = Image {
            width: w,
            height: total_h,
            rgba: vec![0; w as usize * total_h as usize * 4],
        };
        let mut y = 0;
        for &r in sheet {
            let (si, row, fr) = &rows[r];
            blit(&mut a, row, 0, y);
            let fr: Vec<Value> = fr
                .iter()
                .map(|f| {
                    let mut f = f.clone();
                    f["y"] = json!(f["y"].as_u64().unwrap_or(0) + y as u64);
                    f
                })
                .collect();
            index.push(json!({"sequence": si, "atlas": name, "frames": fr}));
            y += row.height + 2;
        }
        png(ctx, &mut out, name.clone(), &a);
        atlases.push(name);
    }
    if !atlases.is_empty() {
        json_file(
            ctx,
            &mut out,
            ex(o, ".frames.json"),
            &json!({"atlas": atlases[0], "atlases": atlases, "sequences": index}),
        );
    }
    if oversized > 0 {
        out.errors.push(format!(
            "{oversized} sequence row(s) exceed the frame atlas cap"
        ));
    }
    out
}

/// Largest frame or cell atlas, in pixels.
const MAX_ATLAS_PX: u64 = 64 << 20;

fn g2d_cell_json(ctx: &Ctx, i: usize, data: &[u8], sig: &str) -> Outcome {
    let mut out = Outcome::new("nds-g2d-cell");
    let o = &ctx.objs[i];
    let r: Result<(Value, Result<Vec<u8>, String>), String> = match sig {
        "NMCR" => strict_then(
            |o| g2d_cell::parse_nmcr_with(data, o),
            g2d_cell::lenient_options(),
        )
        .map(|(f, _)| {
            (
                g2d_cell::json::nmcr_json(&f),
                f.to_bytes().map_err(|e| e.to_string()),
            )
        })
        .map_err(|e| e.to_string()),
        "NMAR" => strict_then(
            |o| g2d_cell::parse_nmar_with(data, o),
            g2d_cell::lenient_options(),
        )
        .map(|(f, _)| {
            (
                g2d_cell::json::nanr_json(&f),
                f.to_bytes().map_err(|e| e.to_string()),
            )
        })
        .map_err(|e| e.to_string()),
        _ => strict_then(
            |o| g2d_cell::parse_nenr_with(data, o),
            g2d_cell::lenient_options(),
        )
        .map(|(f, _)| {
            (
                g2d_cell::json::nenr_json(&f),
                f.to_bytes().map_err(|e| e.to_string()),
            )
        })
        .map_err(|e| e.to_string()),
    };
    match r {
        Ok((v, w)) => {
            json_file(
                ctx,
                &mut out,
                ex(o, &format!(".{}.json", sig.to_ascii_lowercase())),
                &v,
            );
            verify(&mut out, ctx, data, w);
        }
        Err(e) => err(&mut out, sig, e),
    }
    out
}

// ------------------------------------------------------------------ fonts

fn nftr(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-font");
    let o = &ctx.objs[i];
    match ndskit::font::Font::parse(data) {
        Ok(f) => {
            verify(&mut out, ctx, data, f.to_bytes().map_err(|e| e.to_string()));
            out.info = json!({"glyphs": f.glyphs().glyph_count(), "encoding": f.encoding().name()});
            match ndskit::font::glyph_sheet(&f, &ndskit::font::SheetOptions::default()) {
                Ok(img) => png(ctx, &mut out, ex(o, ".sheet.png"), &img),
                Err(e) => err(&mut out, "glyph sheet", e),
            }
            json_file(
                ctx,
                &mut out,
                ex(o, ".metrics.json"),
                &ndskit::font::metrics_json(&f),
            );
            let name = o.name.split('.').next().unwrap_or("font");
            file(
                ctx,
                &mut out,
                ex(o, ".bdf"),
                ndskit::font::bdf(&f, name).as_bytes(),
            );
        }
        Err(e) => err(&mut out, "NFTR", e),
    }
    out
}

// ------------------------------------------------------------------ 3D

fn bindings(f: &G3dFile) -> Vec<(Option<g3d::ResName>, Option<g3d::ResName>)> {
    f.models()
        .map(|ms| {
            ms.models
                .iter()
                .flat_map(|m| m.materials.bindings())
                .collect()
        })
        .unwrap_or_default()
}

fn textures(
    ctx: &Ctx,
    out: &mut Outcome,
    o: &Obj,
    t: &TexSet,
    binds: &[(Option<g3d::ResName>, Option<g3d::ResName>)],
) {
    // A palette-only block: the texture dictionary names textures but no texel data is
    // stored (the textures' data ships in another file); the palettes are exported.
    if t.tex_data.is_empty() && t.tex4x4_data.is_empty() && !t.pltt_data.is_empty() {
        let colors: Vec<String> = t
            .pltt_data
            .chunks_exact(2)
            .map(|c| format!("{:04x}", u16::from_le_bytes([c[0], c[1]])))
            .collect();
        let pal = json!({
            "palettes": t.dict_pltt.entries.iter().enumerate().map(|(k, e)| json!({
                "name": e.name.as_str_lossy(),
                "offset": t.palette(k).map(|p| p.byte_offset()),
            })).collect::<Vec<_>>(),
            "colors_bgr555": colors,
        });
        json_file(
            ctx,
            out,
            format!("export/{}.tex/palettes.json", o.key),
            &pal,
        );
        out.info["textures"] = json!({"count": t.num_textures(), "texel_data": "absent",
                                      "palettes": t.dict_pltt.len()});
        return;
    }
    let (mut bound, mut guessed, mut missing, mut grey_pal, mut pool_pal) = (0, 0, 0, 0, 0);
    for (ti, pi, is_bound) in t.pairs(binds) {
        let tn = t.dict_tex.entries[ti].name.as_str_lossy();
        // A palette-format texture in a block without a palette dictionary (or an empty
        // one) and without palette data is shown with a grey ramp, as character data
        // without a palette is.
        let needs = t.texture(ti).map_or(0, |p| p.format().palette_colors());
        // Without a palette dictionary the stored palette data, when there is any, is
        // read from its start (nothing names another offset).
        let no_dict = pi.is_none() && needs > 0 && t.dict_pltt.entries.is_empty();
        let from_pool = no_dict && !t.pltt_data.is_empty();
        let pn = pi
            .map(|p| t.dict_pltt.entries[p].name.as_str_lossy())
            .unwrap_or_else(|| match (no_dict, from_pool) {
                (true, true) => "pool-start".into(),
                (true, false) => "grey".into(),
                _ => "direct".into(),
            });
        let decoded = if from_pool {
            pool_pal += 1;
            t.decode_with_colors(ti, &t.pltt_data)
        } else if no_dict {
            grey_pal += 1;
            let ramp: Vec<u8> = grey(needs).iter().flat_map(|c| c.to_le_bytes()).collect();
            t.decode_with_colors(ti, &ramp)
        } else {
            t.decode(ti, pi)
        };
        match decoded {
            Ok(d) => {
                missing += d.missing_colors;
                if is_bound {
                    bound += 1;
                } else {
                    guessed += 1;
                }
                let rel = format!(
                    "export/{}.tex/{}__{}.png",
                    o.key,
                    super::walk::safe_component(&tn),
                    super::walk::safe_component(&pn)
                );
                png(ctx, out, rel, &d.image);
            }
            Err(e) => out.errors.push(format!("texture {tn}: {e}")),
        }
    }
    out.info["textures"] = json!({"count": t.num_textures(), "palette_bound": bound,
                                  "palette_guessed": guessed, "missing_colors": missing});
    if grey_pal > 0 {
        out.info["textures"]["palette_none_grey"] = json!(grey_pal);
    }
    if pool_pal > 0 {
        out.info["textures"]["palette_no_dictionary_pool_start"] = json!(pool_pal);
    }
}

fn bmd0(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-g3d");
    let o = &ctx.objs[i];
    let f = match G3dFile::parse(data) {
        Ok(f) => f,
        Err(e) => {
            err(&mut out, "BMD0", e);
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(f.write()));
    let Some(ms) = f.models() else {
        out.errors.push("no MDL0 block".into());
        return out;
    };
    let names: Vec<String> = ms
        .dict
        .entries
        .iter()
        .map(|e| e.name.as_str_lossy())
        .collect();
    out.info = json!({"models": names});
    let binds = bindings(&f);
    if let Some(t) = f.textures() {
        textures(ctx, &mut out, o, t, &binds);
    }
    // External textures: a BTX0 in the same group.
    let mut ext_file = None;
    if f.textures().is_none() && !binds.is_empty() {
        for pick in pair::rank_wide(ctx, i, &["BTX0"]) {
            if let Ok(t) = G3dFile::parse(ctx.bytes(pick.idx)) {
                if t.textures().is_some() {
                    ext_file = Some((t, pick));
                    break;
                }
            }
        }
    }
    out.pairing = match &ext_file {
        Some((_, p)) => json!({"textures": p.json(ctx), "confidence": p.confidence()}),
        None if f.textures().is_some() => json!({"textures": "embedded", "confidence": "high"}),
        None => json!({"textures": null, "confidence": "none"}),
    };
    let mut sets: Vec<&TexSet> = f.textures().into_iter().collect();
    if let Some((t, _)) = &ext_file {
        sets.extend(t.textures());
    }
    let mut warnings = Vec::new();
    for (mi, m) in ms.models.iter().enumerate() {
        let name = names.get(mi).cloned().unwrap_or_default();
        match g3d::gltf::export_model_with(m, &name, &sets, &ctx.gltf_opts()) {
            Ok(e) => {
                let rel = if ms.models.len() == 1 {
                    ex(o, ".glb")
                } else {
                    ex(
                        o,
                        &format!(".{mi:02}_{}.glb", super::walk::safe_component(&name)),
                    )
                };
                file_as_is(ctx, &mut out, rel, &e.glb);
                warnings.extend(e.warnings.into_iter().take(8));
            }
            Err(e) => out.errors.push(format!("glTF {name}: {e}")),
        }
    }
    if !warnings.is_empty() {
        out.info["gltf_warnings"] = json!(warnings);
    }
    out
}

fn btx0(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-g3d");
    let o = &ctx.objs[i];
    let f = match G3dFile::parse(data) {
        Ok(f) => f,
        Err(e) => {
            err(&mut out, "BTX0", e);
            return out;
        }
    };
    verify(&mut out, ctx, data, Ok(f.write()));
    out.info = json!({});
    let Some(t) = f.textures() else {
        out.errors.push("no TEX0 block".into());
        return out;
    };
    // Palette bindings from the models that use these textures.
    let mut binds = Vec::new();
    let mut used = Vec::new();
    let mut picks: Vec<Pick> = pair::rank(ctx, i, &["BMD0"])
        .into_iter()
        .filter(|p| p.how != "nearest")
        .collect();
    let name = picks.first().copied();
    if let Some((ps, how)) = pair::code_override(ctx, i, "models", name) {
        picks = ps.into_iter().map(|idx| Pick { idx, how }).collect();
    }
    let mut conf = "none";
    for pick in picks {
        if let Ok(m) = G3dFile::parse(ctx.bytes(pick.idx)) {
            if m.textures().is_none() {
                binds.extend(bindings(&m));
                used.push(pick.json(ctx));
                conf = if pick.how == "code-high" {
                    "high"
                } else {
                    "medium"
                };
            }
        }
    }
    out.pairing = json!({"models": used, "confidence": conf});
    textures(ctx, &mut out, o, t, &binds);
    out
}

impl<'a> Ctx<'a> {
    fn model_glb(&self, idx: usize) -> Arc<Option<ModelGlb>> {
        if let Some(m) = self.models.lock().unwrap().get(&idx) {
            return m.clone();
        }
        let built = (|| {
            let f = G3dFile::parse(self.bytes(idx)).ok()?;
            let ms = f.models()?;
            let model = ms.models.first()?;
            let glb = g3d::gltf::export_file_with(&f, None, 0, &self.gltf_opts())
                .ok()?
                .glb;
            let opts = g3d_anim::gltf::GltfOptions::from_model(model);
            let nodes = opts.node_names.as_ref().map_or(0, Vec::len);
            let name = ms
                .dict
                .entries
                .first()
                .map(|e| e.name.as_str_lossy())
                .unwrap_or_default();
            Some(ModelGlb {
                glb,
                opts,
                nodes,
                name,
            })
        })();
        let arc = Arc::new(built);
        self.models.lock().unwrap().insert(idx, arc.clone());
        arc
    }
}

/// Stored keyframes of a joint animation (no per-frame sampling): each track's source,
/// frame step and values as stored, with the rotation tables decoded to matrices.
fn bca_compact(f: &g3d_anim::Nsbca) -> Value {
    use g3d_anim::bca::{FxArray, RotTrack, ScaleTrack, TrackInfo, TransTrack};
    let info = |t: &TrackInfo| {
        let step = match t.step {
            g3d_anim::frame::FrameStep::One => 1,
            g3d_anim::frame::FrameStep::Two => 2,
            g3d_anim::frame::FrameStep::Four => 4,
        };
        json!({"step": step, "last_interp": t.last_interp})
    };
    let fxa = |a: &FxArray| -> Vec<i32> {
        match a {
            FxArray::Fx16(v) => v.iter().map(|&x| x as i32).collect(),
            FxArray::Fx32(v) => v.clone(),
        }
    };
    let anims: Vec<Value> = f
        .dict
        .entries
        .iter()
        .zip(&f.anims)
        .map(|((name, _), a)| {
            let nodes: Vec<Value> = a
                .tags
                .iter()
                .enumerate()
                .map(|(n, t)| {
                    let trans = t.trans.as_ref().map(|c| {
                        c.iter()
                            .map(|tr| match tr {
                                TransTrack::Const(v) => json!(v),
                                TransTrack::Anim { info: ti, data, .. } => {
                                    json!({"keys": info(ti), "values": fxa(data)})
                                }
                            })
                            .collect::<Vec<_>>()
                    });
                    let rot = t.rot.as_ref().map(|r| match r {
                        RotTrack::Const(ix) => json!({"const": ix}),
                        RotTrack::Anim { info: ti, idx, .. } => {
                            json!({"keys": info(ti), "rot_idx": idx})
                        }
                    });
                    let scale = t.scale.as_ref().map(|c| {
                        c.iter()
                            .map(|s| match s {
                                ScaleTrack::Const { scale, .. } => json!(scale),
                                ScaleTrack::Anim { info: ti, data, .. } => json!({
                                    "keys": info(ti),
                                    "values": data.iter().map(|p| p[0]).collect::<Vec<_>>(),
                                }),
                            })
                            .collect::<Vec<_>>()
                    });
                    json!({"index": n, "node": t.node_id(), "flag": t.flag,
                           "trans": trans, "rot": rot, "scale": scale})
                })
                .collect();
            json!({
                "name": name.as_str_lossy(), "num_frame": a.num_frame, "flag": a.flag,
                "nodes": nodes,
                "rot3": a.rot3.iter().map(|r| r.matrix()).collect::<Vec<_>>(),
                "rot5": a.rot5.iter().map(|r| r.matrix()).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "format": "BCA0",
        "fixed_point_one": 4096,
        "note": "stored keyframes as fixed-point integers (divide by fixed_point_one); rot_idx indexes rot3 (bit 15 set) or rot5 (bit 15 clear) by the low 15 bits; matrices row-major in the G3D row-vector convention",
        "animations": anims,
    })
}

fn g3d_anim(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-g3d-anim");
    let o = &ctx.objs[i];
    let a = match AnyAnim::parse(data) {
        Ok(a) => a,
        Err(e) => {
            err(&mut out, &o.sig, e);
            return out;
        }
    };
    verify(&mut out, ctx, data, a.to_bytes().map_err(|e| e.to_string()));
    out.info = json!({"animations": a.len(), "residue": !a.residue().is_empty()});
    let AnyAnim::Joint(bca) = &a else {
        json_file(ctx, &mut out, ex(o, ".json"), &a.to_json());
        return out;
    };
    if ctx.opts.anim_frames {
        json_file(ctx, &mut out, ex(o, ".frames.json"), &a.to_json());
    }
    json_file(ctx, &mut out, ex(o, ".json"), &bca_compact(bca));
    // Pair with a model: glb with the animation attached; else a standalone glTF.
    let max_node = bca
        .anims
        .iter()
        .flat_map(|j| j.tags.iter().map(|t| t.node_id() as usize + 1))
        .max()
        .unwrap_or(0);
    let mut paired = None;
    for pick in pair::rank_wide(ctx, i, &["BMD0"]) {
        let m = ctx.model_glb(pick.idx);
        if let Some(mg) = m.as_ref() {
            if mg.nodes >= max_node {
                paired = Some((pick, m));
                break;
            }
        }
    }
    let name = paired.as_ref().map(|(p, _): &(Pick, _)| *p);
    if let Some((p, how)) = pair::code_override(ctx, i, "model", name) {
        let m = ctx.model_glb(p[0]);
        if m.as_ref().as_ref().is_some_and(|mg| mg.nodes >= max_node) {
            paired = Some((Pick { idx: p[0], how }, m));
        } else {
            pair::code_veto(
                ctx,
                i,
                "model",
                "the model has fewer nodes than the animation names".into(),
            );
        }
    }
    match paired {
        Some((pick, m)) => {
            let mg = m.as_ref().as_ref().unwrap();
            match g3d_anim::gltf::animate_model_glb(&mg.glb, bca, &mg.opts) {
                Ok((glb, _)) => {
                    // The model's textures are already compressed.
                    file_as_is(ctx, &mut out, ex(o, ".glb"), &glb);
                    let mut pj = pick.json(ctx);
                    pj["model"] = json!(mg.name);
                    out.pairing = json!({"model": pj, "confidence": pick.confidence(),
                                         "nodes_fit": true});
                }
                Err(e) => out.errors.push(format!("animate model: {e}")),
            }
        }
        None => {
            let (doc, _) = g3d_anim::gltf::nsbca_to_gltf(bca, &Default::default());
            json_file(ctx, &mut out, ex(o, ".gltf"), &doc);
            out.pairing = json!({"model": null, "confidence": "none"});
        }
    }
    out
}

// ------------------------------------------------------------------ sound

fn sseq(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-snd");
    match snd::Sseq::parse(data) {
        Ok(s) => {
            verify(&mut out, ctx, data, s.to_bytes().map_err(|e| e.to_string()));
            match snd::midi::sseq_to_smf(&s) {
                Ok(m) => file(ctx, &mut out, ex(&ctx.objs[i], ".mid"), &m),
                Err(e) => err(&mut out, "MIDI", e),
            }
        }
        Err(e) => err(&mut out, "SSEQ", e),
    }
    out
}

fn ssar(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-snd");
    let o = &ctx.objs[i];
    match snd::Ssar::parse(data) {
        Ok(s) => {
            verify(&mut out, ctx, data, s.to_bytes().map_err(|e| e.to_string()));
            let names: Option<Vec<Option<String>>> =
                serde_json::from_value(o.meta["seq_names"].clone()).ok();
            json_file(ctx, &mut out, ex(o, ".json"), &s.to_json(names.as_deref()));
            for (k, e) in s.entries.iter().enumerate() {
                if e.offset.is_none() {
                    continue;
                }
                let nm = names
                    .as_ref()
                    .and_then(|n| n.get(k).cloned().flatten())
                    .map(|n| format!("_{}", super::walk::safe_component(&n)))
                    .unwrap_or_default();
                match snd::midi::ssar_to_smf(&s, k) {
                    Ok(m) => file(ctx, &mut out, ex(o, &format!("/{k:03}{nm}.mid")), &m),
                    Err(e) => out.errors.push(format!("MIDI {k}: {e}")),
                }
            }
            out.info = json!({"sequences": s.entries.len()});
        }
        Err(e) => err(&mut out, "SSAR", e),
    }
    out
}

fn sbnk(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-snd");
    let o = &ctx.objs[i];
    match snd::Sbnk::parse(data) {
        Ok(b) => {
            verify(&mut out, ctx, data, b.to_bytes().map_err(|e| e.to_string()));
            let arcs = o.meta["wave_arcs"].as_array().map(|a| {
                let mut v: [Option<String>; 4] = Default::default();
                for (k, x) in a.iter().take(4).enumerate() {
                    v[k] = x["name"]
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| x["index"].as_u64().map(|n| format!("WAVEARC_{n:04}")));
                }
                v
            });
            json_file(ctx, &mut out, ex(o, ".json"), &b.to_json(arcs));
        }
        Err(e) => err(&mut out, "SBNK", e),
    }
    out
}

fn wave_info(w: &snd_wave::WaveData) -> Value {
    let p = &w.param;
    json!({"format": p.format.label(), "rate": p.rate, "loop": p.loop_flag,
           "samples": p.sample_count()})
}

fn swar(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-snd-wave");
    let o = &ctx.objs[i];
    match snd_wave::Swar::parse(data) {
        Ok(s) => {
            verify(&mut out, ctx, data, Ok(s.to_bytes()));
            for (k, w) in s.waves.iter().enumerate() {
                match w.to_wav() {
                    Ok(b) => file(ctx, &mut out, ex(o, &format!("/{k:03}.wav")), &b),
                    Err(e) => out.errors.push(format!("wave {k}: {e}")),
                }
            }
            out.info = json!({"waves": s.waves.iter().map(wave_info).collect::<Vec<_>>()});
        }
        Err(e) => err(&mut out, "SWAR", e),
    }
    out
}

fn swav(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-snd-wave");
    match snd_wave::Swav::parse(data) {
        Ok(s) => {
            verify(&mut out, ctx, data, Ok(s.to_bytes()));
            out.info = wave_info(&s.wave);
            match s.wave.to_wav() {
                Ok(b) => file(ctx, &mut out, ex(&ctx.objs[i], ".wav"), &b),
                Err(e) => err(&mut out, "WAV", e),
            }
        }
        Err(e) => err(&mut out, "SWAV", e),
    }
    out
}

fn strm(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-snd-wave");
    match snd_wave::Strm::parse(data) {
        Ok(s) => {
            verify(&mut out, ctx, data, Ok(s.to_bytes()));
            out.info = json!({"format": s.head.format.label(), "channels": s.head.channels,
                              "rate": s.head.rate, "samples": s.head.sample_count, "loop": s.head.loop_flag});
            match s.to_wav() {
                Ok(b) => file(ctx, &mut out, ex(&ctx.objs[i], ".wav"), &b),
                Err(e) => err(&mut out, "WAV", e),
            }
        }
        Err(e) => err(&mut out, "STRM", e),
    }
    out
}
