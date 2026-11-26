//! `ndskit save`: inspect, verify and edit cartridge backup-memory saves.
//!
//! - `save info <file> [--map M]` — size, device class, and which map's layout matches.
//! - `save verify <file> --map M [--json]` — every check, unit by unit; exit status 1 when
//!   the save would be rejected.
//! - `save get <file> --map M [field...] [--json]` — field values with their covering
//!   checksums and value rules (`unchecked` = any value is accepted once checksums are
//!   fixed).
//! - `save set <file> --map M -o <out> <field>=<value>... [--no-fix]` — write fields, then
//!   recompute checksums unless `--no-fix`.
//! - `save fix <file> --map M -o <out>` — recompute every checksum.
//!
//! `M` is a field map (`ndskit.save-map/1` JSON) or a directory of maps; with a directory
//! the best-matching map is used. Maps describe particular programs and are supplied by
//! the user; the tool carries only the container families. Field ids are `path` or
//! `path[instance]` (`slot`, copy, chunk or entry name, as `get` lists them).

use std::path::{Path, PathBuf};

use ndskit::save::{self, FieldId, FieldMap, SaveFormat, Value};
use serde_json::json;

type R<T> = Result<T, String>;

fn read_map(path: &Path) -> R<FieldMap> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    FieldMap::from_json_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Every map named by `--map` (a file, or the `.json` files of a directory).
fn maps(arg: &str) -> R<Vec<(PathBuf, FieldMap)>> {
    let p = Path::new(arg);
    if !p.is_dir() {
        return Ok(vec![(p.to_path_buf(), read_map(p)?)]);
    }
    let mut paths: Vec<PathBuf> = std::fs::read_dir(p)
        .map_err(|e| format!("{arg}: {e}"))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    // A directory may hold other JSON; only valid maps take part.
    Ok(paths
        .into_iter()
        .filter_map(|p| read_map(&p).ok().map(|m| (p, m)))
        .collect())
}

/// The layout to use for `data`: the map itself, or the best match in a directory.
fn select(arg: Option<&str>, data: &[u8]) -> R<(PathBuf, Box<dyn SaveFormat>)> {
    let arg = arg.ok_or("--map is required")?;
    let all = maps(arg)?;
    if all.len() == 1 && !Path::new(arg).is_dir() {
        let (p, m) = all.into_iter().next().ok_or("no map")?;
        let f = m.open().map_err(|e| format!("{}: {e}", p.display()))?;
        return Ok((p, f));
    }
    let mut best: Option<(u32, PathBuf, Box<dyn SaveFormat>)> = None;
    for (p, m) in all {
        let Ok(f) = m.open() else { continue };
        let d = f.detect(data);
        if d.matched && best.as_ref().is_none_or(|b| d.score > b.0) {
            best = Some((d.score, p, f));
        }
    }
    best.map(|(_, p, f)| (p, f))
        .ok_or_else(|| format!("no map in {arg} matches this save"))
}

fn read(path: &str) -> R<Vec<u8>> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

fn write(path: &str, data: &[u8]) -> R<()> {
    std::fs::write(path, data).map_err(|e| format!("{path}: {e}"))
}

/// Size, device class, and which map's layout matches (`map`: a field map or a
/// directory of maps).
pub fn info(file: &str, map: Option<&str>) -> R<crate::Report> {
    let data = &read(file)?[..];
    let mut out = String::new();
    let mut rows = Vec::new();
    let classes = save::device_classes(data.len());
    out.push_str(&format!(
        "file       {file}\nsize       {} bytes ({})\n",
        data.len(),
        if classes.is_empty() {
            "no standard device size".to_string()
        } else {
            classes.join(", ")
        }
    ));
    let blank = if data.iter().all(|&b| b == 0xFF) {
        Some("erased (all 0xff)")
    } else if data.iter().all(|&b| b == 0) {
        Some("all zero")
    } else {
        None
    };
    if let Some(b) = blank {
        out.push_str(&format!("content    {b}\n"));
    }
    let mut doc = json!({"size": data.len(), "device_classes": classes, "content": blank});
    if let Some(m) = map {
        let mut any = false;
        for (p, fm) in maps(m)? {
            let f = match fm.open() {
                Ok(f) => f,
                Err(e) => {
                    out.push_str(&format!("map        {}: {e}\n", p.display()));
                    rows.push(json!({"map": p.display().to_string(), "error": e.to_string()}));
                    continue;
                }
            };
            let d = f.detect(data);
            let v = f.verify(data);
            if d.matched || !Path::new(m).is_dir() {
                any |= d.matched;
                rows.push(
                    json!({"map": p.display().to_string(), "family": fm.family.name(),
                    "matched": d.matched, "score": d.score, "verdict": v.verdict.label()}),
                );
                out.push_str(&format!(
                    "map        {}  family {}  {}  score {}  verdict {}\n",
                    p.display(),
                    fm.family.name(),
                    if d.matched {
                        "matches"
                    } else {
                        "does not match"
                    },
                    d.score,
                    v.verdict.label()
                ));
            }
        }
        if !any && Path::new(m).is_dir() {
            out.push_str("map        none of the maps matches\n");
        }
        doc["maps"] = json!(rows);
    }
    Ok(crate::Report::new(out, doc))
}

/// Every check, unit by unit; the report fails when the save would be rejected.
pub fn verify(file: &str, map: Option<&str>) -> R<crate::Report> {
    let data = &read(file)?[..];
    let (_, f) = select(map, data)?;
    let r = f.verify(data);
    let mut report = crate::Report::new(String::new(), r.to_json());
    {
        let mut out = format!(
            "family     {}\nverdict    {}\n",
            r.family,
            r.verdict.label()
        );
        let erased = r
            .units
            .iter()
            .filter(|u| u.state == save::UnitState::Erased)
            .count();
        if erased > 0 {
            out.push_str(&format!("erased     {erased} unit(s)\n"));
        }
        for u in r
            .units
            .iter()
            .filter(|u| u.state != save::UnitState::Erased)
        {
            out.push_str(&format!(
                "{:<24} {:<8} {} 0x{:x}..0x{:x}\n",
                u.name,
                u.state.label(),
                if u.selected { "loaded " } else { "       " },
                u.span.start,
                u.span.end
            ));
            for c in &u.checks {
                out.push_str(&format!(
                    "    {:<4} {:<20} {:<26} at 0x{:x}  stored {}  expected {}\n",
                    if c.ok { "ok" } else { "FAIL" },
                    c.name,
                    c.kind.label(),
                    c.at,
                    c.stored,
                    c.expected
                ));
            }
        }
        for n in &r.notes {
            out.push_str(&format!("note: {n}\n"));
        }
        report.text = out;
    }
    if !r.ok() {
        report.failure = Some(format!("save would be rejected ({})", r.verdict.label()));
    }
    Ok(report)
}

/// Field values (all, or `ids`) with their covering checksums and value rules.
pub fn get(file: &str, map: Option<&str>, ids: &[String]) -> R<crate::Report> {
    let data = &read(file)?[..];
    let (_, f) = select(map, data)?;
    let r = f.verify(data);
    let all = f.field_status(data, &r);
    let wanted: Vec<_> = if ids.is_empty() {
        all
    } else {
        let mut v = Vec::new();
        for s in ids {
            let id = FieldId::parse(s).map_err(|e| e.to_string())?;
            // Validate the id (and report why) even when it has no status row.
            f.get(data, &id).map_err(|e| format!("{s}: {e}"))?;
            v.extend(all.iter().filter(|x| x.id == id).cloned());
        }
        v
    };
    let rows: Vec<_> = wanted.iter().map(|s| s.to_json()).collect();
    let mut out = String::new();
    for s in &wanted {
        let def = f.field(&s.id.path);
        out.push_str(&format!(
            "{:<36} {:<28} at 0x{:06x}  {:<10} {}{}\n",
            s.id.to_string(),
            short(&s.value),
            s.at,
            def.map(|d| d.ty.label()).unwrap_or_default(),
            s.rule.as_deref().unwrap_or("unchecked"),
            if s.checksums.is_empty() {
                String::new()
            } else {
                format!("; covered by {}", s.checksums.join(", "))
            }
        ));
    }
    Ok(crate::Report::new(out, json!(rows)))
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 28 {
        format!("{}...", s.chars().take(25).collect::<String>())
    } else {
        s
    }
}

/// Write `<field>=<value>` assignments, recompute checksums unless `no_fix`, and write
/// the result to `out_path`.
pub fn set(
    file: &str,
    map: Option<&str>,
    out_path: &str,
    assigns: &[String],
    no_fix: bool,
) -> R<crate::Report> {
    let data = &read(file)?[..];
    if assigns.is_empty() {
        return Err("set needs <field>=<value>".into());
    }
    let (_, f) = select(map, data)?;
    let mut sets = Vec::new();
    let mut fixed = Vec::new();
    let mut d = data.to_vec();
    let mut msg = String::new();
    for a in assigns {
        let (k, v) = a
            .split_once('=')
            .ok_or_else(|| format!("{a}: expected <field>=<value>"))?;
        let id = FieldId::parse(k).map_err(|e| e.to_string())?;
        let def = f
            .field(&id.path)
            .ok_or_else(|| format!("no field {:?}", id.path))?;
        let value = Value::parse(def.ty, v).map_err(|e| format!("{k}: {e}"))?;
        let before = f.get(&d, &id).map_err(|e| format!("{k}: {e}"))?;
        f.set(&mut d, &id, &value)
            .map_err(|e| format!("{k}: {e}"))?;
        msg.push_str(&format!("set {id}: {before} -> {value}\n"));
        sets.push(json!({"field": id.to_string(), "before": before.to_string(), "after": value.to_string()}));
    }
    if !no_fix {
        for c in f.fix(&mut d).map_err(|e| e.to_string())? {
            msg.push_str(&format!("fixed {c}\n"));
            fixed.push(c.to_string());
        }
    }
    let r = f.verify(&d);
    msg.push_str(&format!("verdict {}\n", r.verdict.label()));
    write(out_path, &d)?;
    let doc = json!({"set": sets, "fixed": fixed, "verdict": r.verdict.label()});
    Ok(crate::Report::new(msg, doc))
}

/// Recompute every checksum and write the result to `out_path`.
pub fn fix(file: &str, map: Option<&str>, out_path: &str) -> R<crate::Report> {
    let data = &read(file)?[..];
    let (_, f) = select(map, data)?;
    let mut d = data.to_vec();
    let mut msg = String::new();
    let changed = f.fix(&mut d).map_err(|e| e.to_string())?;
    if changed.is_empty() {
        msg.push_str("every checksum already matches\n");
    }
    let fixed: Vec<String> = changed.iter().map(|c| c.to_string()).collect();
    for c in changed {
        msg.push_str(&format!("fixed {c}\n"));
    }
    let verdict = f.verify(&d).verdict.label();
    msg.push_str(&format!("verdict {verdict}\n"));
    write(out_path, &d)?;
    Ok(crate::Report::new(
        msg,
        json!({"fixed": fixed, "verdict": verdict}),
    ))
}

// ---- declarative definitions (`--def`: ndskit.save-def/1 or a bare save-constraint document) -------

fn read_def(path: &str) -> R<save::SaveDef> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    save::SaveDef::from_json_str(&text).map_err(|e| format!("{path}: {e}"))
}

fn def_value(d: &save::SaveDef, name: &str, s: &str) -> R<Value> {
    use save::def::Encoding as E;
    if let Some(f) = d.field(name) {
        return match f.encoding {
            E::Ascii => Ok(Value::Text(s.to_string())),
            E::Bytes | E::ShiftJis => {
                Value::parse(save::FieldType::Bytes(f.width), s).map_err(|e| e.to_string())
            }
            E::I8 | E::I16 | E::I32 => {
                Value::parse(save::FieldType::I32, s).map_err(|e| e.to_string())
            }
            _ => save::field_uint(s)
                .map(Value::UInt)
                .map_err(|e| e.to_string()),
        };
    }
    if let Some(c) = &d.container {
        let id = FieldId::parse(name).map_err(|e| e.to_string())?;
        let fd = c
            .field(&id.path)
            .ok_or_else(|| format!("no field {name:?}"))?;
        return Value::parse(fd.ty, s).map_err(|e| e.to_string());
    }
    Err(format!("no field {name:?}"))
}

/// Every guard, declared checksum, field rule and container check of a definition.
pub fn def_verify(file: &str, def: &str) -> R<crate::Report> {
    let data = read(file)?;
    let d = read_def(def)?;
    let r = d.check(&data);
    let mut out = String::new();
    for f in &r.findings {
        out.push_str(&format!(
            "{:<4} {:<9} {:<32} {}\n",
            if f.ok { "ok" } else { "FAIL" },
            f.kind,
            f.name,
            f.detail
        ));
    }
    let mut rep = crate::Report::new(out, r.to_json());
    if !r.ok() {
        rep.failure = Some(format!(
            "save would be rejected: {} failure(s)",
            r.failures().len()
        ));
    }
    Ok(rep)
}

/// Field values of a definition (all declared fields, or `ids`; container field ids too).
pub fn def_get(file: &str, def: &str, ids: &[String]) -> R<crate::Report> {
    let data = read(file)?;
    let d = read_def(def)?;
    let names: Vec<String> = if ids.is_empty() {
        d.fields.iter().map(|f| f.name.clone()).collect()
    } else {
        ids.to_vec()
    };
    let mut rows = Vec::new();
    let mut out = String::new();
    for n in &names {
        let v = d.get(&data, n).map_err(|e| format!("{n}: {e}"))?;
        let cs = d
            .field(n)
            .map(|f| d.checksums_over(f.range()))
            .unwrap_or_default();
        out.push_str(&format!("{:<40} {:<28} {}\n", n, short(&v), cs.join(", ")));
        rows.push(json!({"name": n, "value": v.to_json(), "checksums": cs}));
    }
    Ok(crate::Report::new(out, json!(rows)))
}

/// Write fields through a definition: value rules enforced unless `ignore_rules`, then
/// checksums recomputed and the result re-verified unless `no_fix`.
pub fn def_set(
    file: &str,
    def: &str,
    out_path: &str,
    assigns: &[String],
    no_fix: bool,
    ignore_rules: bool,
) -> R<crate::Report> {
    let data = read(file)?;
    let d = read_def(def)?;
    let mut edits = Vec::new();
    for a in assigns {
        let (k, v) = a
            .split_once('=')
            .ok_or_else(|| format!("{a}: expected <field>=<value>"))?;
        edits.push((k.to_string(), def_value(&d, k, v)?));
    }
    let out = if no_fix {
        let mut b = data.clone();
        for (k, v) in &edits {
            d.set(&mut b, k, v, ignore_rules)
                .map_err(|e| e.to_string())?;
        }
        b
    } else {
        d.synthesize(&data, &edits, ignore_rules)
            .map_err(|e| e.to_string())?
    };
    write(out_path, &out)?;
    let r = d.check(&out);
    let msg = format!(
        "{} edit(s); definition check {}\n",
        edits.len(),
        if r.ok() { "ok" } else { "FAILS" }
    );
    Ok(crate::Report::new(
        msg,
        json!({"edits": edits.iter().map(|(k, v)| json!({"field": k, "value": v.to_json()})).collect::<Vec<_>>(),
               "check": r.to_json()}),
    ))
}

/// Recompute every checksum a definition declares (and its container's).
pub fn def_fix(file: &str, def: &str, out_path: &str) -> R<crate::Report> {
    let mut data = read(file)?;
    let d = read_def(def)?;
    let changed = d.fix(&mut data).map_err(|e| e.to_string())?;
    write(out_path, &data)?;
    let ok = d.check(&data).ok();
    Ok(crate::Report::new(
        format!(
            "fixed {}\ndefinition check {}\n",
            if changed.is_empty() {
                "nothing".to_string()
            } else {
                changed.join(", ")
            },
            if ok { "ok" } else { "FAILS" }
        ),
        json!({"fixed": changed, "ok": ok}),
    ))
}

/// A definition's cross-kit save-constraint document.
pub fn def_constraints(def: &str) -> R<crate::Report> {
    let d = read_def(def)?;
    Ok(crate::Report::pretty(d.constraints.clone()))
}

/// An `ndskit.save-map/1` field map as a definition, optionally bound to a natural save.
pub fn migrate(
    map: &str,
    title_key: &str,
    natural: Option<&str>,
    out_path: &str,
) -> R<crate::Report> {
    let m = read_map(Path::new(map))?;
    let nat = natural.map(read).transpose()?;
    let d = save::def::migrate_map(&m, title_key, nat.as_deref()).map_err(|e| e.to_string())?;
    let text = format!(
        "{}\n",
        serde_json::to_string_pretty(&d.to_json()).unwrap_or_default()
    );
    write(out_path, text.as_bytes())?;
    let mut msg = format!(
        "definition {title_key}: {} checksums, {} fields, container {}\n",
        d.checksums.len(),
        d.fields.len(),
        m.family.name()
    );
    let mut doc = json!({"checksums": d.checksums.len(), "fields": d.fields.len(),
                         "family": m.family.name()});
    if let Some(n) = &nat {
        let r = d.check(n);
        msg.push_str(&format!(
            "natural save {}\n",
            if r.ok() { "verifies" } else { "fails" }
        ));
        for f in r.failures() {
            msg.push_str(&format!("  {f}\n"));
        }
        doc["natural_check"] = r.to_json();
    }
    Ok(crate::Report::new(msg, doc))
}
