//! Corpus test (samples stay outside git).
//!
//! `NDSKIT_BMG_SAMPLES=<dir>`: every `*.bmg` must parse, write back byte-identically,
//! decode every message and STR1 string, survive escaped-text and JSON export/import
//! byte-identically, and the converter relayout is tallied.
use std::path::Path;

use nds_text::{export, Bmg, Message};

fn files(dir: &Path, ext: &str) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .expect("read samples dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == ext))
        .collect();
    v.sort();
    v
}

#[test]
fn bmg_corpus() {
    let Ok(dir) = std::env::var("NDSKIT_BMG_SAMPLES") else {
        eprintln!("NDSKIT_BMG_SAMPLES not set; skipping");
        return;
    };
    let mut n = 0;
    let mut fails = Vec::new();
    let mut canonical = 0;
    let mut messages = 0usize;
    let mut tags = 0usize;
    let mut raws = 0usize;
    let mut strings = 0usize;
    for p in files(Path::new(&dir), "bmg") {
        n += 1;
        let data = std::fs::read(&p).unwrap();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        let r = (|| -> Result<(), String> {
            let b = Bmg::parse(&data).map_err(|e| format!("parse: {e}"))?;
            if b.to_bytes().map_err(|e| e.to_string())? != data {
                return Err("write differs".into());
            }
            let codec = b.codec().map_err(|e| e.to_string())?;
            let msgs = b.messages().map_err(|e| format!("messages: {e}"))?;
            for (i, m) in msgs.iter().enumerate() {
                messages += 1;
                for s in &m.segments {
                    match s {
                        nds_text::Segment::Tag(_) => tags += 1,
                        nds_text::Segment::Raw(_) => raws += 1,
                        _ => {}
                    }
                }
                let back = Message::from_escaped(&m.to_escaped())
                    .map_err(|e| format!("msg {i} escaped: {e}"))?;
                if &back != m {
                    return Err(format!("msg {i}: escaped form differs"));
                }
                let pool = b.data().unwrap();
                let off = b.info().unwrap().entries[i].offset as usize;
                let enc = codec.encode_terminated(&back).map_err(|e| e.to_string())?;
                if pool.get(off..off + enc.len()) != Some(&enc[..]) {
                    return Err(format!("msg {i}: re-encode differs"));
                }
            }
            strings += b.string_pool().map_err(|e| format!("STR1: {e}"))?.len();
            if b.canonical_data().map_err(|e| e.to_string())? == b.data().unwrap() {
                canonical += 1;
            }
            // JSON export -> import -> identical bytes.
            let j = export::bmg_to_json(&b).map_err(|e| format!("json: {e}"))?;
            let text = serde_json::to_string(&j).unwrap();
            let v: serde_json::Value = serde_json::from_str(&text).unwrap();
            let mut c = b.clone();
            export::apply_json(&mut c, &v).map_err(|e| format!("import: {e}"))?;
            if c.to_bytes().unwrap() != data {
                return Err("json import differs".into());
            }
            // PO export -> import.
            let po = export::bmg_to_po(&b, &name).map_err(|e| format!("po: {e}"))?;
            // Fill every msgstr with its msgid: still byte-identical.
            let mut filled = String::new();
            let mut last_id = String::new();
            for line in po.lines() {
                if let Some(r) = line.strip_prefix("msgid ") {
                    last_id = r.to_string();
                }
                if line == "msgstr \"\"" && last_id != "\"\"" {
                    filled.push_str(&format!("msgstr {last_id}\n"));
                } else {
                    filled.push_str(line);
                    filled.push('\n');
                }
            }
            let po = filled;
            let mut c = b.clone();
            export::apply_po(&mut c, &po).map_err(|e| format!("po import: {e}"))?;
            if c.to_bytes().unwrap() != data {
                return Err("po import differs".into());
            }
            // Edit: append to message 0 and every STR1 string, relayout, re-parse.
            let mut c = b.clone();
            let mut j = j.clone();
            if let Some(m) = j["messages"].get_mut(0) {
                let t = format!("{}Edit", m["text"].as_str().unwrap());
                m["text"] = serde_json::json!(t);
            }
            for s in j["strings"].as_array_mut().into_iter().flatten() {
                let t = format!("{}X", s["text"].as_str().unwrap());
                s["text"] = serde_json::json!(t);
            }
            export::apply_json(&mut c, &j).map_err(|e| format!("edit: {e}"))?;
            let bytes = c.to_bytes().unwrap();
            let r = Bmg::parse(&bytes).map_err(|e| format!("edited parse: {e}"))?;
            let rm = r.messages().unwrap();
            if !rm.is_empty() && !rm[0].to_escaped().ends_with("Edit") {
                return Err("edit lost".into());
            }
            if rm.len() > 1 && rm[1..] != msgs[1..] {
                return Err("edit changed other messages".into());
            }
            for (_, s) in r.string_pool().unwrap() {
                if !s.plain().ends_with('X') {
                    return Err("STR1 edit lost".into());
                }
            }
            Ok(())
        })();
        if let Err(e) = r {
            fails.push(format!("{name}: {e}"));
        }
    }
    eprintln!(
        "bmg corpus: {n} files, {} ok, {} failed; {messages} messages, {tags} tags, \
         {raws} raw runs, {strings} STR1 strings; converter relayout identical {canonical}/{n}",
        n - fails.len(),
        fails.len()
    );
    for f in fails.iter().take(30) {
        eprintln!("  FAIL {f}");
    }
    assert!(fails.is_empty());
}

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// `NDSKIT_TEXT_SAMPLES=<dir>` (survey samples, `<release-key>/<file>`): every STRL and
/// GNAL file and every file where an offset table is detected must write back
/// byte-identically; offset tables must also survive an unchanged relayout and an edit.
#[test]
fn engine_text_corpus() {
    use nds_text::offtab::OffsetTable;
    use nds_text::TextEncoding;
    use std::collections::{BTreeMap, BTreeSet};
    let Ok(dir) = std::env::var("NDSKIT_TEXT_SAMPLES") else {
        eprintln!("NDSKIT_TEXT_SAMPLES not set; skipping");
        return;
    };
    let mut files = Vec::new();
    walk(Path::new(&dir), &mut files);
    files.sort();
    let encs = [
        TextEncoding::Utf8,
        TextEncoding::ShiftJis,
        TextEncoding::Utf16Le,
        TextEncoding::Cp1252,
    ];
    // format -> (files, ok, codes, failures)
    type Tally = (usize, usize, BTreeSet<String>, Vec<String>);
    let mut stats: BTreeMap<&str, Tally> = BTreeMap::new();
    let mut identical_relayout = 0usize;
    let mut gnal_unsupported = 0usize;
    for p in &files {
        let Ok(data) = std::fs::read(p) else { continue };
        let code = p
            .parent()
            .and_then(|d| d.file_name())
            .map(|n| n.to_string_lossy().chars().take(4).collect::<String>())
            .unwrap_or_default();
        let name = p.display().to_string();
        let mut record = |fmt: &'static str, r: Result<(), String>| {
            let s = stats.entry(fmt).or_default();
            s.0 += 1;
            match r {
                Ok(()) => {
                    s.1 += 1;
                    s.2.insert(code.clone());
                }
                Err(e) => s.3.push(format!("{name}: {e}")),
            }
        };
        if nds_text::bmg::is_bmg(&data) {
            continue;
        }
        if nds_text::strl::is_strl(&data) {
            let r = nds_text::strl::Strl::parse(&data)
                .map_err(|e| e.to_string())
                .and_then(|s| {
                    (s.to_bytes().map_err(|e| e.to_string())? == data)
                        .then_some(())
                        .ok_or("write differs".to_string())
                });
            record("STRL", r);
            continue;
        }
        if nds_text::gnal::is_gnal(&data) {
            match nds_text::gnal::Gnal::parse(&data) {
                Ok(g) => record(
                    "GNAL",
                    match g.to_bytes() {
                        Ok(b) if b == data => Ok(()),
                        Ok(_) => Err("write differs".to_string()),
                        Err(e) => Err(e.to_string()),
                    },
                ),
                Err(formatkit_core::Error::Unsupported(_)) => gnal_unsupported += 1,
                Err(e) => record("GNAL", Err(e.to_string())),
            }
            continue;
        }
        if let Some(t) = OffsetTable::detect(&data, &encs, 3) {
            let r = (|| -> Result<(), String> {
                if t.to_bytes() != data {
                    return Err("write differs".into());
                }
                let strings = t.strings();
                let mut e = t.clone();
                e.set_strings(&strings).map_err(|e| e.to_string())?;
                let re = OffsetTable::parse(&e.to_bytes(), &t.layout).map_err(|e| e.to_string())?;
                if re.strings() != strings {
                    return Err("relayout changed strings".into());
                }
                if e.to_bytes() == data {
                    identical_relayout += 1;
                }
                let mut s2 = strings.clone();
                if let Some(first) = s2.iter_mut().find(|m| !m.plain().is_empty()) {
                    *first = Message::from_escaped(&format!("{}+", first.to_escaped()))
                        .map_err(|e| e.to_string())?;
                }
                let mut e2 = t.clone();
                e2.set_strings(&s2).map_err(|e| e.to_string())?;
                let re2 =
                    OffsetTable::parse(&e2.to_bytes(), &t.layout).map_err(|e| e.to_string())?;
                if re2.strings() != s2 {
                    return Err("edit lost".into());
                }
                Ok(())
            })();
            record("offset-table", r);
        }
    }
    let mut failed = 0;
    for (fmt, (n, ok, codes, fails)) in &stats {
        eprintln!(
            "{fmt}: {n} files, {ok} byte-identical, {} failed, {} game codes",
            fails.len(),
            codes.len()
        );
        for f in fails.iter().take(10) {
            eprintln!("  FAIL {f}");
        }
        failed += fails.len();
    }
    eprintln!(
        "offset-table unchanged relayout identical: {identical_relayout}; GNAL other variants (unsupported): {gnal_unsupported}"
    );
    assert_eq!(failed, 0);
}
