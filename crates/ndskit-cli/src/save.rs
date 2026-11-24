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

const USAGE: &str = "usage: ndskit save info <file> [--map M]
       ndskit save verify <file> --map M [--json]
       ndskit save get <file> --map M [field...] [--json]
       ndskit save set <file> --map M -o <out> <field>=<value>... [--no-fix]
       ndskit save fix <file> --map M -o <out>
  M: a field map (.json) or a directory of field maps";

#[derive(Default)]
struct Opts {
    map: Option<String>,
    out: Option<String>,
    json: bool,
    no_fix: bool,
    rest: Vec<String>,
}

fn opts(args: &[String]) -> R<Opts> {
    let mut o = Opts::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--map" => o.map = Some(it.next().ok_or("--map needs a path")?.clone()),
            "-o" | "--out" => o.out = Some(it.next().ok_or("-o needs a path")?.clone()),
            "--json" => o.json = true,
            "--no-fix" => o.no_fix = true,
            s if s.starts_with("--") => return Err(format!("unknown option {s}\n{USAGE}")),
            _ => o.rest.push(a.clone()),
        }
    }
    Ok(o)
}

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
    let arg = arg.ok_or_else(|| format!("--map is required\n{USAGE}"))?;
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

pub fn run(args: &[String]) -> R<()> {
    let Some((cmd, rest)) = args.split_first() else {
        return Err(USAGE.into());
    };
    let o = opts(rest)?;
    let Some((file, extra)) = o.rest.split_first() else {
        return Err(USAGE.into());
    };
    let data = read(file)?;
    match cmd.as_str() {
        "info" => info(file, &data, o.map.as_deref()),
        "verify" => verify(&data, &o),
        "get" => get(&data, &o, extra),
        "set" => set(&data, &o, extra),
        "fix" => fix(&data, &o),
        _ => Err(USAGE.into()),
    }
}

fn info(file: &str, data: &[u8], map: Option<&str>) -> R<()> {
    let mut out = String::new();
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
    if let Some(m) = map {
        let mut any = false;
        for (p, fm) in maps(m)? {
            let f = match fm.open() {
                Ok(f) => f,
                Err(e) => {
                    out.push_str(&format!("map        {}: {e}\n", p.display()));
                    continue;
                }
            };
            let d = f.detect(data);
            let v = f.verify(data);
            if d.matched || !Path::new(m).is_dir() {
                any |= d.matched;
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
    }
    crate::emit(&out)
}

fn verify(data: &[u8], o: &Opts) -> R<()> {
    let (_, f) = select(o.map.as_deref(), data)?;
    let r = f.verify(data);
    if o.json {
        crate::emit(&format!(
            "{}\n",
            serde_json::to_string_pretty(&r.to_json()).unwrap_or_default()
        ))?;
    } else {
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
        crate::emit(&out)?;
    }
    if r.ok() {
        Ok(())
    } else {
        Err(format!("save would be rejected ({})", r.verdict.label()))
    }
}

fn get(data: &[u8], o: &Opts, ids: &[String]) -> R<()> {
    let (_, f) = select(o.map.as_deref(), data)?;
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
    if o.json {
        let rows: Vec<_> = wanted.iter().map(|s| s.to_json()).collect();
        return crate::emit(&format!(
            "{}\n",
            serde_json::to_string_pretty(&json!(rows)).unwrap_or_default()
        ));
    }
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
    crate::emit(&out)
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 28 {
        format!("{}...", s.chars().take(25).collect::<String>())
    } else {
        s
    }
}

fn set(data: &[u8], o: &Opts, assigns: &[String]) -> R<()> {
    let out_path = o.out.as_deref().ok_or("set needs -o <out>")?;
    if assigns.is_empty() {
        return Err(format!("set needs <field>=<value>\n{USAGE}"));
    }
    let (_, f) = select(o.map.as_deref(), data)?;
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
    }
    if !o.no_fix {
        for c in f.fix(&mut d).map_err(|e| e.to_string())? {
            msg.push_str(&format!("fixed {c}\n"));
        }
    }
    let r = f.verify(&d);
    msg.push_str(&format!("verdict {}\n", r.verdict.label()));
    write(out_path, &d)?;
    crate::emit(&msg)
}

fn fix(data: &[u8], o: &Opts) -> R<()> {
    let out_path = o.out.as_deref().ok_or("fix needs -o <out>")?;
    let (_, f) = select(o.map.as_deref(), data)?;
    let mut d = data.to_vec();
    let mut msg = String::new();
    let changed = f.fix(&mut d).map_err(|e| e.to_string())?;
    if changed.is_empty() {
        msg.push_str("every checksum already matches\n");
    }
    for c in changed {
        msg.push_str(&format!("fixed {c}\n"));
    }
    msg.push_str(&format!("verdict {}\n", f.verify(&d).verdict.label()));
    write(out_path, &d)?;
    crate::emit(&msg)
}
