//! Text through `nds-text`: MessageEditor message resources (JSON, PO and escaped
//! text), the engine string tables (`STRL`, `GNAL`, offset tables) and plain text files
//! (encoding detected, exported as UTF-8 with the lossless escaped form).

use ndskit::text::{
    self, bmg, detect, export, fixrec, gnal, mesgtab, offtab::OffsetTable, strl, Codec, TagStyle,
    TextEncoding,
};
use serde_json::json;

use super::decode::{ex, file, json_file, verify, Ctx, Outcome};

/// Extensions of files that are plain text when they decode as text. `cell`: one
/// engine's object settings, read by its loader as `KEY: value` lines (a token up to
/// `:`, then values up to the line feed); their `CELL_` start is not a binary magic.
const TEXT_EXTS: [&str; 20] = [
    "txt", "csv", "xml", "ini", "h", "c", "lua", "html", "htm", "stt", "kbdmap", "cfg", "json",
    "def", "lst", "sadl", "tsv", "inf", "bat", "cell",
];

/// Extensions the offset-table detector is tried on (the survey's containers).
const TABLE_EXTS: [&str; 9] = [
    "bin", "dat", "str", "txf", "lan", "loc", "arch", "gtxt", "tbl",
];

/// Largest file the detectors are run on.
const MAX_SCAN: usize = 1 << 20;

/// Smallest share of bytes in text runs for a plain text file.
const MIN_COVERAGE: f32 = 0.9;

/// Text for object `i`, or `None` when it is not a text container this module knows.
pub fn text(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    if bmg::is_bmg(data) {
        return Some(message_resource(ctx, i, data));
    }
    if mesgtab::is_mesg_table(data) {
        // Same `MESG` signature as MessageEditor's resources, so the same format bucket.
        let mut out = table(
            ctx,
            i,
            data,
            "MESG",
            mesgtab::MesgTable::parse(data).map(|t| {
                let w = t.to_bytes();
                (t.to_json(), w)
            }),
        );
        if out.info.is_object() {
            out.info["variant"] = json!("message-table");
        }
        return Some(out);
    }
    if strl::is_strl(data) {
        return Some(table(
            ctx,
            i,
            data,
            "STRL",
            strl::Strl::parse(data).map(|t| {
                let w = t.to_bytes();
                (t.to_json(), w)
            }),
        ));
    }
    if gnal::is_gnal(data) {
        return Some(table(
            ctx,
            i,
            data,
            "GNAL",
            gnal::Gnal::parse(data).map(|t| {
                let w = t.to_bytes();
                (t.to_json(), w)
            }),
        ));
    }
    if data.len() > MAX_SCAN {
        return None;
    }
    let ext = ctx.objs[i].ext.as_str();
    if TEXT_EXTS.contains(&ext) || has_bom(data) {
        if let Some(out) = plain(ctx, i, data) {
            return Some(out);
        }
    }
    if TABLE_EXTS.contains(&ext) {
        let encs = [
            TextEncoding::Utf8,
            TextEncoding::ShiftJis,
            TextEncoding::Utf16Le,
            TextEncoding::Cp1252,
        ];
        if let Some(t) = OffsetTable::detect(data, &encs, 3) {
            let mut out = Outcome::new("nds-text");
            out.info = json!({"kind": "offset-table", "layout": format!("{:?}", t.layout),
                              "strings": t.offsets.len()});
            verify(&mut out, ctx, data, Ok(t.to_bytes()));
            let v = json!({
                "format": "offset-table",
                "layout": format!("{:?}", t.layout),
                "strings": t.strings().iter().map(|m| m.to_escaped()).collect::<Vec<_>>(),
            });
            json_file(ctx, &mut out, ex(&ctx.objs[i], ".text.json"), &v);
            return Some(out);
        }
        if let Some(t) = fixrec::FixedRecords::detect(data) {
            let mut out = Outcome::new("nds-text");
            out.info = json!({"kind": "fixed-records", "width": t.width,
                              "records": t.records.len()});
            verify(&mut out, ctx, data, t.to_bytes().map_err(|e| e.to_string()));
            json_file(ctx, &mut out, ex(&ctx.objs[i], ".text.json"), &t.to_json());
            return Some(out);
        }
    }
    None
}

/// True when `data` reads as plain text in some encoding.
pub fn looks_like_text(data: &[u8]) -> bool {
    data.len() <= MAX_SCAN && detect::detect(data, &[], MIN_COVERAGE).best.is_some()
}

fn has_bom(d: &[u8]) -> bool {
    d.starts_with(b"\xef\xbb\xbf") || d.starts_with(b"\xff\xfe") || d.starts_with(b"\xfe\xff")
}

fn message_resource(ctx: &Ctx, i: usize, data: &[u8]) -> Outcome {
    let mut out = Outcome::new("nds-text");
    let o = &ctx.objs[i];
    let b = match text::Bmg::parse(data) {
        Ok(b) => b,
        Err(e) => {
            out.errors.push(format!("MESG: {e}"));
            return out;
        }
    };
    verify(&mut out, ctx, data, b.to_bytes().map_err(|e| e.to_string()));
    match b.messages() {
        Ok(msgs) => {
            out.info = json!({"kind": "MESG", "messages": msgs.len(),
                              "charset": b.charset.name()});
            let escaped: String = msgs
                .iter()
                .enumerate()
                .map(|(k, m)| format!("{k}\t{}\n", m.to_escaped().replace('\n', "\\n")))
                .collect();
            file(ctx, &mut out, ex(o, ".messages.txt"), escaped.as_bytes());
        }
        Err(e) => out.errors.push(format!("messages: {e}")),
    }
    match export::bmg_to_json(&b) {
        Ok(v) => json_file(ctx, &mut out, ex(o, ".json"), &v),
        Err(e) => out.errors.push(format!("JSON: {e}")),
    }
    let name = if o.name.is_empty() { &o.key } else { &o.name };
    match export::bmg_to_po(&b, name) {
        Ok(po) => file(ctx, &mut out, ex(o, ".po"), po.as_bytes()),
        Err(e) => out.errors.push(format!("PO: {e}")),
    }
    out
}

fn table(
    ctx: &Ctx,
    i: usize,
    data: &[u8],
    kind: &str,
    parsed: formatkit_core::Result<(serde_json::Value, formatkit_core::Result<Vec<u8>>)>,
) -> Outcome {
    let mut out = Outcome::new("nds-text");
    match parsed {
        Ok((v, w)) => {
            out.info = json!({"kind": kind});
            verify(&mut out, ctx, data, w.map_err(|e| e.to_string()));
            json_file(ctx, &mut out, ex(&ctx.objs[i], ".text.json"), &v);
        }
        Err(e) => out.errors.push(format!("{kind}: {e}")),
    }
    out
}

/// A plain text file: the detected encoding, a UTF-8 copy (undecodable bytes as
/// `[raw:..]`, the lossless escaped form) and a check that the escaped form encodes back
/// to the stored bytes. `None` when the bytes do not read as text.
fn plain(ctx: &Ctx, i: usize, data: &[u8]) -> Option<Outcome> {
    let d = detect::detect(data, &[], MIN_COVERAGE);
    let best = d.best?;
    let enc = if best == "ascii" {
        TextEncoding::Utf8
    } else {
        TextEncoding::from_name(&best)?
    };
    let codec = Codec::new(enc, TagStyle::None);
    let m = codec.decode_all(data);
    let mut out = Outcome::new("nds-text");
    out.info = json!({"kind": "text", "encoding": best, "coverage": d.best_coverage});
    verify(
        &mut out,
        ctx,
        data,
        codec.encode(&m).map_err(|e| e.to_string()),
    );
    file(
        ctx,
        &mut out,
        ex(&ctx.objs[i], ".utf8.txt"),
        m.to_escaped().as_bytes(),
    );
    Some(out)
}
