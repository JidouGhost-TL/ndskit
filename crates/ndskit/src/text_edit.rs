//! `ndskit text`: the text modification round trip on a cartridge image.
//!
//! - `text show <rom> <path> [container]` lists the strings of one text resource with
//!   the keys `text patch` uses.
//! - `text glyphs <rom> <font-path> <text>` lists the characters a font cannot draw.
//! - `text patch <rom> <out.nds> <plan.json> [--report r.json] [--allow-missing-glyphs]`
//!   applies a plan of string edits and rebuilds the image.
//!
//! A resource path is an FNT path, optionally followed by `#member` segments that walk
//! into NARC archives (`/data/msg.narc#/msg/menu.bmg`, or a member id: `#12`). At
//! every level stored compression is peeled before parsing and re-applied, in the same
//! shape, after editing: tagged DS streams (LZ77 `0x10`/`0x11`, Huffman, RLE, filters)
//! and the `LZ77`-prefixed wrappers of [`ndskit::compress::wrapped`].
//!
//! Containers: MessageEditor message resources (`MESGbmg1`, key = message index), `GNAL`
//! (key = `entry.line`), `.STRL` (key = record index), offset-table files (`offtab`,
//! key = entry index) and plain text files (`text:<encoding>`, key `0`: the text up to
//! the first zero unit; whatever follows is kept). Values are the lossless escaped form
//! of [`ndskit::text::Message`] (`[GG:NNNN:params]` tags, `\[` and `\\`).
//!
//! Plan (JSON):
//! ```json
//! {"fonts": ["/font/main.nftr"],
//!  "edits": [{"path": "/msg/title.bmg", "container": "auto",
//!             "set": {"3": "New text"}, "fonts": ["/font/other.nftr"]}]}
//! ```
//! Before anything is built, every new string is encoded in its container's encoding
//! and checked against the listed NFTR fonts' code maps; characters a font has no glyph
//! for stop the build unless `--allow-missing-glyphs` is given. After the build the
//! output image is opened again, every edited resource is re-extracted through the same
//! layers, and each key is compared with the requested text (and every other key with
//! its original) — the edit-and-reparse proof.
use std::collections::{BTreeMap, HashMap};

use ndskit::compress::{self, wrapped, DEFAULT_MAX_OUTPUT};
use ndskit::font::Font;
use ndskit::fs::{FileSystem, Repacker as FsRepacker};
use ndskit::narc::{Narc, Repacker as NarcRepacker};
use ndskit::text::bmg::{is_bmg, Bmg};
use ndskit::text::gnal::{is_gnal, Gnal};
use ndskit::text::offtab::OffsetTable;
use ndskit::text::strl::{is_strl, Strl};
use ndskit::text::{Codec, Message, TagStyle, TextEncoding};
use serde_json::{json, Value};

type R<T> = Result<T, String>;

fn err<E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> String + '_ {
    move |e| format!("{what}: {e}")
}

// ---------------------------------------------------------------- compression layers

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layer {
    Wrapped(wrapped::Wrapper),
    Tagged(u8),
    /// A 4-byte `nftr` prefix in front of an `RTFN` font (read-only: fonts are not edited).
    NftrPrefix,
}

impl Layer {
    fn name(self) -> String {
        match self {
            Layer::Wrapped(w) => w.name().to_string(),
            Layer::Tagged(t) => format!("tagged-0x{t:02x}"),
            Layer::NftrPrefix => "nftr-prefix".to_string(),
        }
    }
}

fn recognized(data: &[u8]) -> bool {
    is_bmg(data)
        || is_gnal(data)
        || is_strl(data)
        || Narc::parse(data).is_ok()
        || data.starts_with(b"RTFN")
}

/// Peel stored compression. `mode`: "auto" (wrappers always; a tagged stream when the
/// raw bytes are not themselves a recognized container), "none", or "tagged".
fn peel(data: &[u8], mode: &str) -> R<(Vec<Layer>, Vec<u8>)> {
    let mut layers = Vec::new();
    let mut cur = data.to_vec();
    if mode == "none" {
        return Ok((layers, cur));
    }
    for _ in 0..4 {
        if wrapped::detect(&cur).is_some() {
            let (w, out) =
                wrapped::decode(&cur, DEFAULT_MAX_OUTPUT).map_err(err("LZ77 wrapper"))?;
            layers.push(Layer::Wrapped(w));
            cur = out;
            continue;
        }
        if cur.starts_with(b"nftr") && cur.get(4..8) == Some(b"RTFN") {
            layers.push(Layer::NftrPrefix);
            cur.drain(..4);
            continue;
        }
        if (mode == "tagged" || !recognized(&cur)) && !cur.is_empty() {
            if let Some(out) = compress::probe(&cur, DEFAULT_MAX_OUTPUT) {
                layers.push(Layer::Tagged(cur[0]));
                cur = out.bytes;
                continue;
            }
        }
        break;
    }
    Ok((layers, cur))
}

fn rewrap(layers: &[Layer], data: Vec<u8>) -> R<Vec<u8>> {
    let mut cur = data;
    for l in layers.iter().rev() {
        cur = match *l {
            Layer::Wrapped(w) => wrapped::encode(w, &cur).map_err(err("LZ77 wrapper encode"))?,
            Layer::Tagged(t) => compress::encode(t, &cur).map_err(err("tagged encode"))?,
            Layer::NftrPrefix => [b"nftr".as_slice(), &cur].concat(),
        };
    }
    Ok(cur)
}

// ---------------------------------------------------------------- containers

enum Container {
    Bmg(Bmg),
    Gnal(Gnal),
    Strl(Strl),
    OffTab(OffsetTable),
    Text {
        enc: TextEncoding,
        body: Message,
        tail: Vec<u8>,
    },
}

fn parse_encoding(name: &str) -> R<TextEncoding> {
    TextEncoding::from_name(name).ok_or_else(|| format!("unknown encoding {name:?}"))
}

fn open_container(data: &[u8], hint: &str) -> R<Container> {
    let h = hint.split(':').next().unwrap_or("auto");
    match h {
        "auto" | "bmg" if is_bmg(data) => Ok(Container::Bmg(Bmg::parse(data).map_err(err("bmg"))?)),
        "auto" | "gnal" if is_gnal(data) => {
            Ok(Container::Gnal(Gnal::parse(data).map_err(err("GNAL"))?))
        }
        "auto" | "strl" if is_strl(data) => {
            Ok(Container::Strl(Strl::parse(data).map_err(err("STRL"))?))
        }
        "offtab" => {
            let encs: Vec<TextEncoding> = match hint.split_once(':') {
                Some((_, e)) => vec![parse_encoding(e)?],
                None => TextEncoding::ALL.to_vec(),
            };
            OffsetTable::detect(data, &encs, 1)
                .map(Container::OffTab)
                .ok_or_else(|| "no offset-table layout found".to_string())
        }
        "text" => {
            let enc = parse_encoding(hint.split_once(':').map(|x| x.1).unwrap_or("utf-16le"))?;
            let u = enc.unit();
            let end = (0..data.len() / u)
                .map(|i| i * u)
                .find(|&o| data[o..o + u].iter().all(|&b| b == 0))
                .unwrap_or(data.len() - data.len() % u);
            let body = Codec::new(enc, TagStyle::None).decode_all(&data[..end]);
            Ok(Container::Text {
                enc,
                body,
                tail: data[end..].to_vec(),
            })
        }
        _ => Err(format!(
            "not a recognized text container (hint {hint:?}); give \"container\""
        )),
    }
}

impl Container {
    fn kind(&self) -> String {
        match self {
            Container::Bmg(b) => format!(
                "MESGbmg1 ({})",
                b.codec().map(|c| c.encoding.name()).unwrap_or("?")
            ),
            Container::Gnal(g) => format!("GNAL {:?} ({})", g.variant, g.encoding.name()),
            Container::Strl(_) => "STRL (utf-16le)".into(),
            Container::OffTab(t) => format!("offset-table ({})", t.layout.encoding.name()),
            Container::Text { enc, .. } => format!("text ({})", enc.name()),
        }
    }

    fn encoding(&self) -> TextEncoding {
        match self {
            Container::Bmg(b) => b
                .codec()
                .map(|c| c.encoding)
                .unwrap_or(TextEncoding::Utf16Le),
            Container::Gnal(g) => g.encoding,
            Container::Strl(_) => TextEncoding::Utf16Le,
            Container::OffTab(t) => t.layout.encoding,
            Container::Text { enc, .. } => *enc,
        }
    }

    fn entries(&self) -> R<Vec<(String, Message)>> {
        Ok(match self {
            Container::Bmg(b) => b
                .messages()
                .map_err(err("bmg messages"))?
                .into_iter()
                .enumerate()
                .map(|(i, m)| (i.to_string(), m))
                .collect(),
            Container::Gnal(g) => g
                .entries
                .iter()
                .enumerate()
                .flat_map(|(i, e)| {
                    e.lines
                        .iter()
                        .enumerate()
                        .map(move |(j, l)| (format!("{i}.{j}"), l.clone()))
                })
                .collect(),
            Container::Strl(s) => s
                .records
                .iter()
                .enumerate()
                .map(|(i, r)| (i.to_string(), r.text.clone()))
                .collect(),
            Container::OffTab(t) => t
                .strings()
                .into_iter()
                .enumerate()
                .map(|(i, m)| (i.to_string(), m))
                .collect(),
            Container::Text { body, .. } => vec![("0".into(), body.clone())],
        })
    }

    fn apply(&mut self, sets: &BTreeMap<String, Message>) -> R<()> {
        let known: Vec<String> = self.entries()?.into_iter().map(|e| e.0).collect();
        if let Some(k) = sets.keys().find(|k| !known.contains(k)) {
            return Err(format!("no key {k:?} in {}", self.kind()));
        }
        match self {
            Container::Bmg(b) => {
                let mut msgs = b.messages().map_err(err("bmg"))?;
                for (k, m) in sets {
                    msgs[k.parse::<usize>().map_err(err("key"))?] = m.clone();
                }
                b.set_messages(&msgs).map_err(err("bmg relayout"))?;
            }
            Container::Gnal(g) => {
                for (k, m) in sets {
                    let (i, j) = k.split_once('.').ok_or("GNAL key is entry.line")?;
                    let (i, j): (usize, usize) = (
                        i.parse().map_err(err("key"))?,
                        j.parse().map_err(err("key"))?,
                    );
                    g.entries[i].lines[j] = m.clone();
                }
            }
            Container::Strl(s) => {
                for (k, m) in sets {
                    s.records[k.parse::<usize>().map_err(err("key"))?].text = m.clone();
                }
            }
            Container::OffTab(t) => {
                let mut v = t.strings();
                for (k, m) in sets {
                    v[k.parse::<usize>().map_err(err("key"))?] = m.clone();
                }
                t.set_strings(&v).map_err(err("offset-table relayout"))?;
            }
            Container::Text { body, .. } => {
                if let Some(m) = sets.get("0") {
                    *body = m.clone();
                }
            }
        }
        Ok(())
    }

    fn to_bytes(&self) -> R<Vec<u8>> {
        match self {
            Container::Bmg(b) => b.to_bytes().map_err(err("bmg write")),
            Container::Gnal(g) => g.to_bytes().map_err(err("GNAL write")),
            Container::Strl(s) => s.to_bytes().map_err(err("STRL write")),
            Container::OffTab(t) => Ok(t.to_bytes()),
            Container::Text { enc, body, tail } => {
                let mut out = Codec::new(*enc, TagStyle::None)
                    .encode(body)
                    .map_err(err("text encode"))?;
                out.extend_from_slice(tail);
                Ok(out)
            }
        }
    }
}

// ---------------------------------------------------------------- path walking

struct Resource {
    /// Report rows, outermost first.
    layers: Vec<Value>,
    container: Container,
}

fn split_path(p: &str) -> (String, Vec<String>) {
    let mut it = p.split('#');
    let fs = it.next().unwrap_or("").to_string();
    (fs, it.map(str::to_string).collect())
}

fn narc_member_id(n: &Narc, seg: &str) -> R<u16> {
    if let Ok(id) = seg.parse::<u16>() {
        if (id as usize) < n.len() {
            return Ok(id);
        }
    }
    n.lookup(seg)
        .map(|m| m.id)
        .ok_or_else(|| format!("no NARC member {seg:?}"))
}

/// Read a resource through every layer (no edits).
fn read_resource(image: &[u8], fs: &FileSystem, path: &str, hint: &str, mode: &str) -> R<Resource> {
    let (fsp, members) = split_path(path);
    let info = fs.lookup(&fsp).ok_or_else(|| format!("no file {fsp:?}"))?;
    let mut data = fs.data(image, info.id).map_err(err("fs"))?.to_vec();
    let mut layers = vec![json!({"layer": "fs", "path": fsp, "id": info.id, "size": data.len()})];
    for seg in &members {
        let (ls, d) = peel(&data, "auto")?;
        for l in &ls {
            layers.push(json!({"layer": l.name()}));
        }
        let n = Narc::parse(&d).map_err(err("NARC"))?;
        let id = narc_member_id(&n, seg)?;
        data = n.file(id).unwrap_or_default().to_vec();
        layers.push(json!({"layer": "narc", "member": seg, "id": id, "size": data.len()}));
    }
    let (ls, d) = peel(&data, mode)?;
    for l in &ls {
        layers.push(json!({"layer": l.name()}));
    }
    let container = open_container(&d, hint)?;
    layers.push(json!({"layer": "container", "format": container.kind(), "size": d.len()}));
    Ok(Resource { layers, container })
}

struct EditReq {
    members: Vec<String>,
    hint: String,
    mode: String,
    sets: BTreeMap<String, Message>,
    report: Value,
}

/// Apply `reqs` (all below the same stored object `data`) and return the new stored
/// bytes. `depth` indexes into each request's member path.
fn apply_tree(data: &[u8], reqs: &mut [&mut EditReq], depth: usize) -> R<Vec<u8>> {
    let leaf = reqs.iter().all(|r| r.members.len() == depth);
    if leaf {
        if reqs.len() != 1 {
            return Err("two edit entries name the same resource; merge their \"set\" maps".into());
        }
        let r = &mut *reqs[0];
        let (ls, d) = peel(data, &r.mode)?;
        let mut c = open_container(&d, &r.hint)?;
        let before = c.entries()?;
        c.apply(&r.sets)?;
        let new_plain = c.to_bytes()?;
        let new_stored = rewrap(&ls, new_plain.clone())?;
        let layers = r.report["layers"].as_array_mut().expect("layers");
        for l in &ls {
            layers.push(json!({"layer": l.name(), "stored_before": data.len(), "stored_after": new_stored.len()}));
        }
        layers.push(json!({"layer": "container", "format": c.kind(),
            "size_before": d.len(), "size_after": new_plain.len()}));
        let strings: Vec<Value> = r
            .sets
            .iter()
            .map(|(k, m)| {
                let old = before
                    .iter()
                    .find(|e| &e.0 == k)
                    .map(|e| e.1.to_escaped())
                    .unwrap_or_default();
                json!({"key": k, "old": old, "new": m.to_escaped()})
            })
            .collect();
        r.report["strings"] = json!(strings);
        return Ok(new_stored);
    }
    if reqs.iter().any(|r| r.members.len() == depth) {
        return Err("a resource is edited both as a whole and through its members".into());
    }
    let (ls, d) = peel(data, "auto")?;
    let narc = Narc::parse(&d).map_err(err("NARC"))?;
    let mut groups: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
    for (i, r) in reqs.iter().enumerate() {
        groups
            .entry(narc_member_id(&narc, &r.members[depth])?)
            .or_default()
            .push(i);
    }
    let mut rp = NarcRepacker::new(&narc);
    for (id, idx) in &groups {
        let old = narc.file(*id).unwrap_or_default();
        let mut sub: Vec<&mut EditReq> = Vec::new();
        // Split borrows: collect the members of this group.
        for (i, r) in reqs.iter_mut().enumerate() {
            if idx.contains(&i) {
                sub.push(&mut **r);
            }
        }
        let new = apply_tree(old, &mut sub, depth + 1)?;
        for r in sub.iter_mut() {
            prepend(
                &mut r.report,
                vec![
                    json!({"layer": "narc", "member": r.members[depth], "id": id,
                "member_before": old.len(), "member_after": new.len()}),
                ],
            );
        }
        rp.replace(*id, new).map_err(err("NARC replace"))?;
    }
    let built = rp
        .build()
        .map_err(err("NARC build"))?
        .to_bytes()
        .map_err(err("NARC write"))?;
    let stored = rewrap(&ls, built.clone())?;
    for r in reqs.iter_mut() {
        let mut rows: Vec<Value> = ls
            .iter()
            .map(|l| json!({"layer": l.name(), "stored_before": data.len(), "stored_after": stored.len()}))
            .collect();
        rows.push(
            json!({"layer": "narc-archive", "size_before": d.len(), "size_after": built.len()}),
        );
        prepend(&mut r.report, rows);
    }
    Ok(stored)
}

/// Put the rows of an outer level in front of the rows its inner levels already wrote.
fn prepend(report: &mut Value, rows: Vec<Value>) {
    let layers = report["layers"].as_array_mut().expect("layers");
    for row in rows.into_iter().rev() {
        layers.insert(0, row);
    }
}

// ---------------------------------------------------------------- fonts

fn load_font(image: &[u8], fs: &FileSystem, path: &str) -> R<Font> {
    let (fsp, members) = split_path(path);
    let mut data = fs.data_by_path(image, &fsp).map_err(err("font"))?.to_vec();
    for seg in &members {
        let (_, d) = peel(&data, "auto")?;
        let n = Narc::parse(&d).map_err(err("NARC"))?;
        data = n
            .file(narc_member_id(&n, seg)?)
            .unwrap_or_default()
            .to_vec();
    }
    let (_, d) = peel(&data, "auto")?;
    Font::parse(&d).map_err(err(path))
}

fn coverage(fonts: &[(String, Font)], text: &str) -> Vec<Value> {
    fonts
        .iter()
        .map(|(p, f)| {
            let miss: String = f.missing_chars(text).into_iter().collect();
            json!({"font": p, "encoding": f.encoding().name(), "missing": miss})
        })
        .collect()
}

// ---------------------------------------------------------------- commands

/// The characters of `text` that the NFTR font at `font` (an FNT path in `rom`) cannot
/// draw; the report's JSON is the coverage rows.
pub fn glyphs(rom: &str, font: &str, text: &str) -> R<crate::Report> {
    let image = std::fs::read(rom).map_err(err(rom))?;
    let fs = FileSystem::parse(&image).map_err(err(rom))?;
    let f = load_font(&image, &fs, font)?;
    Ok(crate::Report::pretty(json!(coverage(
        &[(font.to_string(), f)],
        text
    ))))
}

/// The strings of one text resource with the keys `patch` uses.
pub fn show(rom: &str, path: &str, hint: &str) -> R<crate::Report> {
    let image = std::fs::read(rom).map_err(err(rom))?;
    let fs = FileSystem::parse(&image).map_err(err(rom))?;
    let r = read_resource(&image, &fs, path, hint, "auto")?;
    let mut out = String::new();
    let names: Vec<String> = r
        .layers
        .iter()
        .map(|l| l["layer"].as_str().unwrap_or("?").to_string())
        .collect();
    out.push_str(&format!(
        "# {} via {}\n",
        r.container.kind(),
        names.join(" > ")
    ));
    let mut rows = Vec::new();
    for (k, m) in r.container.entries()? {
        let escaped = m.to_escaped();
        out.push_str(&format!("{k}\t{}\n", escaped.replace('\n', "\\n")));
        rows.push(json!({"key": k, "text": escaped}));
    }
    let doc =
        json!({"path": path, "container": r.container.kind(), "layers": names, "entries": rows});
    Ok(crate::Report::new(out, doc))
}

/// Apply the plan at `plan_path` to `rom`, write the image to `out_path` and prove every
/// edit by re-extracting it. The report's JSON is the patch report (also written to
/// `report_path`, in which case the report has no text).
pub fn patch(
    rom: &str,
    out_path: &str,
    plan_path: &str,
    report_path: Option<&str>,
    allow_missing: bool,
) -> R<crate::Report> {
    let image = std::fs::read(rom).map_err(err(rom))?;
    let fs = FileSystem::parse(&image).map_err(err(rom))?;
    let plan: Value = serde_json::from_slice(&std::fs::read(plan_path).map_err(err(plan_path))?)
        .map_err(err(plan_path))?;
    let str_list = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect()
    };
    let global_fonts = str_list(&plan["fonts"]);
    let mut font_cache: HashMap<String, Font> = HashMap::new();

    // 1. Requests, encodability and glyph coverage — all before building anything.
    let mut by_fs: BTreeMap<String, Vec<EditReq>> = BTreeMap::new();
    let mut blocked = Vec::new();
    for e in plan["edits"].as_array().ok_or("plan needs \"edits\"")? {
        let path = e["path"].as_str().ok_or("edit needs \"path\"")?;
        let hint = e["container"].as_str().unwrap_or("auto").to_string();
        let mode = e["compression"].as_str().unwrap_or("auto").to_string();
        let current = read_resource(&image, &fs, path, &hint, &mode)?;
        let mut sets = BTreeMap::new();
        let mut checks = Vec::new();
        let mut fonts_here = global_fonts.clone();
        fonts_here.extend(str_list(&e["fonts"]));
        for fp in &fonts_here {
            if !font_cache.contains_key(fp) {
                font_cache.insert(fp.clone(), load_font(&image, &fs, fp)?);
            }
        }
        let fonts: Vec<(String, Font)> = fonts_here
            .iter()
            .map(|p| (p.clone(), font_cache[p].clone()))
            .collect();
        for (k, v) in e["set"].as_object().ok_or("edit needs \"set\"")? {
            let m = Message::from_escaped(v.as_str().ok_or("set values are strings")?)
                .map_err(err(k))?;
            let plain = m.plain();
            let enc = current.container.encoding();
            let encodable: String = plain
                .chars()
                .filter(|&c| !ndskit::text::encoding::encode_char(enc, c, &mut Vec::new()))
                .collect();
            let cov = coverage(&fonts, &plain);
            if !encodable.is_empty() {
                blocked.push(format!(
                    "{path} key {k}: {encodable:?} not encodable in {}",
                    current.container.encoding().name()
                ));
            }
            for c in &cov {
                if c["missing"].as_str().is_some_and(|s| !s.is_empty()) {
                    blocked.push(format!(
                        "{path} key {k}: font {} has no glyph for {}",
                        c["font"], c["missing"]
                    ));
                }
            }
            checks.push(json!({"key": k, "not_encodable": encodable, "fonts": cov}));
            sets.insert(k.clone(), m);
        }
        let (fsp, members) = split_path(path);
        by_fs.entry(fsp.clone()).or_default().push(EditReq {
            members,
            hint,
            mode,
            sets,
            report: json!({"path": path, "layers": [], "checks": checks}),
        });
    }
    let mut report = json!({"rom": rom, "out": out_path, "rom_size_before": image.len()});
    if !blocked.is_empty() && !allow_missing {
        report["blocked"] = json!(blocked);
        report["edits"] = json!(by_fs
            .values()
            .flatten()
            .map(|r| r.report.clone())
            .collect::<Vec<_>>());
        let mut r = finish(report, report_path)?;
        r.failure = Some(format!("refusing to build: {}", blocked.join("; ")));
        return Ok(r);
    }

    // 2. Re-insert through every layer and rebuild the image.
    let mut rp = FsRepacker::new(&image).map_err(err("fs repacker"))?;
    let mut fs_rows = Vec::new();
    for (fsp, reqs) in by_fs.iter_mut() {
        let info = fs.lookup(fsp).ok_or_else(|| format!("no file {fsp:?}"))?;
        let old = fs.data(&image, info.id).map_err(err("fs"))?;
        let mut refs: Vec<&mut EditReq> = reqs.iter_mut().collect();
        let new = apply_tree(old, &mut refs, 0)?;
        for r in refs.iter_mut() {
            prepend(
                &mut r.report,
                vec![json!({"layer": "fs", "path": fsp, "id": info.id,
                "stored_before": old.len(), "stored_after": new.len()})],
            );
        }
        fs_rows.push((info.id, fsp.clone()));
        rp.replace(info.id, new).map_err(err("fs replace"))?;
    }
    let built = rp.build().map_err(err("fs build"))?;
    std::fs::write(out_path, &built.image).map_err(err(out_path))?;
    let crc = |img: &[u8]| u16::from_le_bytes([img[0x15E], img[0x15F]]);
    report["rom_size_after"] = json!(built.image.len());
    report["header_crc_before"] = json!(format!("{:04X}", crc(&image)));
    report["header_crc_after"] = json!(format!("{:04X}", crc(&built.image)));
    report["header_crc_valid"] =
        json!(ndskit::rom::header_crc16(&built.image) == crc(&built.image));
    report["fs_in_place"] = json!(built.in_place);
    report["fs_relocated"] = json!(built.relocated);
    report["changed_bytes"] = json!(
        image
            .iter()
            .zip(&built.image)
            .filter(|(a, b)| a != b)
            .count()
            + image.len().abs_diff(built.image.len())
    );

    // 3. Edit-and-reparse proof on the written image.
    let fs2 = FileSystem::parse(&built.image).map_err(err("output fs"))?;
    let mut all_ok = true;
    for reqs in by_fs.values_mut() {
        for r in reqs.iter_mut() {
            let path = r.report["path"].as_str().unwrap_or_default().to_string();
            let orig = read_resource(&image, &fs, &path, &r.hint, &r.mode)?
                .container
                .entries()?;
            let now = read_resource(&built.image, &fs2, &path, &r.hint, &r.mode)?
                .container
                .entries()?;
            let mut ok = orig.len() == now.len();
            for ((k, o), (k2, n)) in orig.iter().zip(&now) {
                let want = r.sets.get(k).unwrap_or(o);
                ok &= k == k2 && n == want;
            }
            all_ok &= ok;
            r.report["reparse_ok"] = json!(ok);
        }
    }
    report["reparse_ok"] = json!(all_ok);
    report["edits"] = json!(by_fs
        .values()
        .flatten()
        .map(|r| r.report.clone())
        .collect::<Vec<_>>());
    if !blocked.is_empty() {
        report["blocked_but_allowed"] = json!(blocked);
    }
    let mut r = finish(report, report_path)?;
    if !all_ok {
        r.failure = Some("reparse of the written image does not match the plan".into());
    }
    Ok(r)
}

fn finish(report: Value, path: Option<&str>) -> R<crate::Report> {
    let s = serde_json::to_string_pretty(&report).unwrap_or_default() + "\n";
    match path {
        Some(p) => {
            std::fs::write(p, s).map_err(err(p))?;
            Ok(crate::Report::new(String::new(), report))
        }
        None => Ok(crate::Report::new(s, report)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_peel_and_rewrap() {
        let plain = "GNAL"
            .bytes()
            .chain((0..9000u32).map(|i| (i % 251) as u8))
            .collect::<Vec<u8>>();
        for stored in [
            wrapped::encode(wrapped::Wrapper::Chunked, &plain).unwrap(),
            compress::encode(0x10, &plain).unwrap(),
        ] {
            let (ls, d) = peel(&stored, "auto").unwrap();
            assert_eq!(ls.len(), 1);
            assert_eq!(d, plain);
            let back = rewrap(&ls, d).unwrap();
            assert_eq!(peel(&back, "auto").unwrap().1, plain);
        }
        // A recognized container is not mistaken for a compressed stream.
        assert!(peel(&plain, "auto").unwrap().0.is_empty());
    }

    #[test]
    fn text_container_keeps_the_tail() {
        let mut raw: Vec<u8> = "名前".encode_utf16().flat_map(u16::to_le_bytes).collect();
        raw.extend_from_slice(&[0, 0, 0xAA, 0xBB]);
        let mut c = open_container(&raw, "text:utf-16le").unwrap();
        assert_eq!(c.to_bytes().unwrap(), raw);
        let mut sets = BTreeMap::new();
        sets.insert(
            "0".to_string(),
            Message::from_escaped("新しい名前").unwrap(),
        );
        c.apply(&sets).unwrap();
        let out = c.to_bytes().unwrap();
        assert_eq!(&out[out.len() - 4..], &[0, 0, 0xAA, 0xBB]);
        assert_eq!(out.len(), raw.len() + 6);
        sets.insert("1".to_string(), Message::default());
        assert!(c.apply(&sets).is_err());
    }
}
