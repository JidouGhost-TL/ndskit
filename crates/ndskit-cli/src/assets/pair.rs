//! Pairing heuristics for formats that render from other files (screens and cells need
//! character and palette data, models may take external textures, joint animations
//! play on a model).
//!
//! Candidates come from the object's group (the same NARC or SDAT, or the same ROM
//! directory). They are ranked by: same basename (after stripping SDK suffixes such as
//! `_ncgr`), then a name extending the other, then the longest shared name prefix, then
//! distance in file/member order. Each choice records how it was made:
//! `basename` (high confidence), `only` (the group's single candidate; medium),
//! `prefix` (one name extends the other at a word boundary; medium),
//! `best-fit` (fewest missing characters among the nearest candidates; low) or
//! `nearest` (low).
//!
//! When the group has no candidate, [`rank_title`] looks title-wide, but only at names that
//! match (`title-basename`, medium) or extend each other (`title-prefix`, low): engines
//! often keep animations and textures in their own directories. [`rank_best`] orders
//! both: same-name candidates first (group, then title), then the rest of the group,
//! then title-wide prefixes.
//!
//! Screens whose candidates all leave characters missing or have the wrong bit depth
//! fall back to a title-wide fit (`title-fit`, low): character files of the screen's bit
//! depth holding exactly as many characters as the screen names, nearest by shared
//! directory names. Failing that, a group-wide fit (`group-fit`, low): the character files
//! in the screen's group, of its bit depth, sharing the most leading name tokens with it
//! (`104s5` / `104c0`; see [`shared_tokens`]), taken only when exactly one of them leaves
//! no character missing. A guessed (low) pairing that leaves characters missing is not
//! rendered; the row records it under `rejected`.
//!
//! Pairings found in the program code (`--pairing <file>`, see [`CodePairs`]) are merged
//! over these: a high-confidence code pairing replaces the name pick (`code-high`),
//! except a same-basename pick unless the code evidence is a single call; a
//! medium one replaces only a weak pick (`nearest`, `best-fit`, `only`, `group-fit` and the
//! `title-*` picks, or none) (`code-medium`); a low one is only recorded. Every code
//! pairing for an object is listed under the row's `pairing.code`, with whether it was
//! applied, the name pick it met, and whether it agrees with the pick that was used. A
//! code pick for character data that leaves characters missing where the name pick left
//! none is not applied (`vetoed`).

use std::collections::HashMap;

use serde_json::{json, Value};

use super::decode::Ctx;

#[derive(Debug, Clone, Copy)]
pub struct Pick {
    pub idx: usize,
    pub how: &'static str,
}

impl Pick {
    pub fn confidence(&self) -> &'static str {
        match self.how {
            "basename" => "high",
            "code-high" | "embedded-path" => "high",
            "only" | "prefix" | "title-basename" | "code-medium" | "code-name" => "medium",
            _ => "low",
        }
    }

    pub fn json(&self, ctx: &Ctx) -> Value {
        json!({"path": ctx.objs[self.idx].path, "how": self.how, "row": self.idx})
    }
}

/// The weakest of several confidences (`none` when any part is missing).
pub fn combine(parts: &[Option<&str>]) -> &'static str {
    let rank = |c: Option<&str>| match c {
        Some("high") => 3,
        Some("medium") => 2,
        Some("low") => 1,
        _ => 0,
    };
    match parts.iter().map(|c| rank(*c)).min().unwrap_or(0) {
        3 => "high",
        2 => "medium",
        1 => "low",
        _ => "none",
    }
}

/// Lowercase basename without extensions or SDK type suffixes.
pub fn stem(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    let mut s = base.split('.').next().unwrap_or(base).to_ascii_lowercase();
    const SUFFIXES: [&str; 22] = [
        "_ncgr", "_nclr", "_nscr", "_ncer", "_nanr", "_ncbr", "_nmcr", "_nmar", "_ncpr", "_nsbmd",
        "_nsbtx", "_nsbca", "_nsbtp", "_nsbta", "_nsbma", "_nsbva", "_nbfc", "_nbfp", "_nbfs",
        "_bmd", "_btx", "_bca",
    ];
    for suf in SUFFIXES {
        if let Some(t) = s.strip_suffix(suf) {
            s = t.to_string();
            break;
        }
    }
    s
}

/// Candidates for object `i` with one of `sigs` (signatures, or extensions for
/// headerless data), best first.
pub fn rank(ctx: &Ctx, i: usize, sigs: &[&str]) -> Vec<Pick> {
    let me = &ctx.objs[i];
    let my_stem = stem(&me.name);
    let mut c: Vec<(u8, usize, usize, usize)> = ctx
        .group_of(i)
        .iter()
        .copied()
        .filter(|&j| j != i)
        .filter(|&j| {
            let o = &ctx.objs[j];
            sigs.iter().any(|s| *s == o.sig || *s == o.ext)
        })
        .map(|j| {
            let o = &ctx.objs[j];
            let st = stem(&o.name);
            let tier = if my_stem.is_empty() {
                2
            } else if st == my_stem {
                0
            } else if related(&st, &my_stem) {
                1
            } else {
                2
            };
            (
                tier,
                usize::MAX - lcp(&st, &my_stem),
                o.order.abs_diff(me.order),
                j,
            )
        })
        .collect();
    c.sort();
    let only = c.len() == 1;
    c.into_iter()
        .map(|(tier, _, _, idx)| Pick {
            idx,
            how: match tier {
                0 => "basename",
                _ if only => "only",
                1 => "prefix",
                _ => "nearest",
            },
        })
        .collect()
}

/// Directory names two paths share (as a set, case-insensitive), so
/// `/a/Screen/English/x` and `/a/Character/English/x` share `a` and `english`.
pub fn shared_dirs(a: &str, b: &str) -> usize {
    let dirs = |p: &str| -> Vec<String> {
        let mut v: Vec<String> = p
            .split(['/', ':', '#'])
            .map(str::to_ascii_lowercase)
            .collect();
        v.pop();
        v.retain(|d| !d.is_empty());
        v
    };
    let (da, db) = (dirs(a), dirs(b));
    da.iter().filter(|d| db.contains(d)).count()
}

/// Name tokens of a stem: runs of letters, runs of digits, and runs of anything else.
fn tokens(s: &str) -> Vec<&str> {
    let class = |c: char| {
        if c.is_ascii_alphabetic() {
            0
        } else if c.is_ascii_digit() {
            1
        } else {
            2
        }
    };
    let mut v = Vec::new();
    let mut start = 0;
    let mut prev = None;
    for (k, c) in s.char_indices() {
        let cl = class(c);
        if prev.is_some_and(|p| p != cl) {
            v.push(&s[start..k]);
            start = k;
        }
        prev = Some(cl);
    }
    if start < s.len() {
        v.push(&s[start..]);
    }
    v
}

/// Leading name tokens two stems share, counted only when the shared part holds a
/// letter or digit token (`104s5` and `104c0` share `104`; `4s5` and `40c0` share
/// nothing; `menu_up_02` and `menu_up_bg` share `menu`, `_`, `up`, `_`).
pub fn shared_tokens(a: &str, b: &str) -> usize {
    let (ta, tb) = (tokens(a), tokens(b));
    let n = ta.iter().zip(&tb).take_while(|(x, y)| x == y).count();
    if ta[..n]
        .iter()
        .any(|t| t.starts_with(|c: char| c.is_ascii_alphanumeric()))
    {
        n
    } else {
        0
    }
}

fn lcp(a: &str, b: &str) -> usize {
    a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count()
}

/// One stem extends the other at a word boundary (`dancing_bg` / `dancing_bg_back`).
fn related(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    short.len() >= 3
        && long.starts_with(short)
        && matches!(
            long.as_bytes()[short.len()],
            b'_' | b'-' | b'.' | b'0'..=b'9'
        )
}

/// Title-wide candidates outside `i`'s group whose names match or extend `i`'s.
pub fn rank_title(ctx: &Ctx, i: usize, sigs: &[&str]) -> Vec<Pick> {
    let me = &ctx.objs[i];
    let my_stem = stem(&me.name);
    if my_stem.is_empty() {
        return Vec::new();
    }
    let mut c: Vec<(u8, usize, usize, usize)> = sigs
        .iter()
        .flat_map(|s| ctx.by_sig.get(s).map(Vec::as_slice).unwrap_or(&[]))
        .copied()
        .filter(|&j| ctx.objs[j].group != me.group)
        .filter_map(|j| {
            let st = stem(&ctx.objs[j].name);
            let tier = if st == my_stem {
                0
            } else if related(&st, &my_stem) {
                1
            } else {
                return None;
            };
            // Ties go to the candidate sharing the most directory names
            // (`Screen/English/x` pairs with `Character/English/x`).
            Some((
                tier,
                usize::MAX - lcp(&st, &my_stem),
                usize::MAX - shared_dirs(&me.path, &ctx.objs[j].path),
                j,
            ))
        })
        .collect();
    c.sort();
    c.into_iter()
        .map(|(tier, _, _, idx)| Pick {
            idx,
            how: if tier == 0 {
                "title-basename"
            } else {
                "title-prefix"
            },
        })
        .collect()
}

/// Same-name candidates (group, then title-wide), then the other group candidates, then
/// title-wide prefix matches.
pub fn rank_best(ctx: &Ctx, i: usize, sigs: &[&str]) -> Vec<Pick> {
    let group = rank(ctx, i, sigs);
    let title = rank_title(ctx, i, sigs);
    let mut v: Vec<Pick> = group
        .iter()
        .filter(|p| p.how == "basename")
        .copied()
        .collect();
    v.extend(title.iter().filter(|p| p.how == "title-basename"));
    v.extend(group.iter().filter(|p| p.how != "basename"));
    v.extend(title.iter().filter(|p| p.how != "title-basename"));
    v
}

/// Group candidates, then title-wide name matches.
pub fn rank_wide(ctx: &Ctx, i: usize, sigs: &[&str]) -> Vec<Pick> {
    let mut v = rank(ctx, i, sigs);
    v.extend(rank_title(ctx, i, sigs));
    v
}

#[cfg(test)]
mod tests {
    use super::shared_tokens;

    #[test]
    fn shared_tokens_stop_at_token_boundaries() {
        assert_eq!(shared_tokens("104s5", "104c0"), 1);
        assert_eq!(shared_tokens("4s5", "40c0"), 0);
        assert_eq!(shared_tokens("menu_up_02", "menu_up_bg"), 4);
        assert_eq!(shared_tokens("_a", "_b"), 0);
        assert_eq!(shared_tokens("bg01", "bg_save"), 1);
        assert_eq!(shared_tokens("", "x"), 0);
    }
}

/// One pairing found in the program code, resolved to object indices.
#[derive(Debug, Clone)]
pub struct CodePair {
    pub role: String,
    pub partners: Vec<usize>,
    /// Partner paths that name no object of this walk.
    pub unresolved: Vec<String>,
    /// `high`, `medium` or `low`.
    pub confidence: String,
    pub why: String,
    pub sites: u64,
}

/// Pairings from a code-analysis file: a JSON object with a `pairs` array whose entries
/// carry `subject` (an object path as `assets.jsonl` writes it), `role` (`palette`,
/// `characters`, `cells`, `model`, `models`), `partner` (a list of paths), `confidence`
/// (`high`/`medium`/`low`), and optionally `why` and `sites`. A subject naming a file that
/// was split into members (`<path>#k`) resolves to its first member of the subject's
/// format.
#[derive(Debug, Default)]
pub struct CodePairs {
    by_subject: HashMap<usize, Vec<CodePair>>,
    /// What happened when a code pairing met the name pick: `(object, role)` → facts
    /// for `pairing.code` (the name pick it met, a veto).
    events: std::sync::Mutex<HashMap<(usize, String), Value>>,
    /// Entries whose subject names no object.
    pub unresolved_subjects: usize,
}

/// Signatures a role's partner may have.
fn role_sigs(role: &str) -> &'static [&'static str] {
    match role {
        "palette" => &["NCLR", "NCPR", "NCCL"],
        "characters" => &["NCGR", "NCBR", "NCCG", "RGCA"],
        "cells" => &["NCER"],
        "model" | "models" => &["BMD0"],
        _ => &[],
    }
}

impl CodePairs {
    /// Resolve the entries of `doc` against the walked objects (`paths[i]`, `sigs[i]`).
    pub fn resolve(doc: &Value, paths: &[&str], sigs: &[&str]) -> Self {
        let mut index: HashMap<&str, usize> = HashMap::new();
        for (i, p) in paths.iter().enumerate() {
            index.entry(p).or_insert(i);
        }
        let find = |p: &str, want: &[&str]| -> Option<usize> {
            if let Some(&i) = index.get(p) {
                if want.is_empty() || want.contains(&sigs[i]) {
                    return Some(i);
                }
            }
            let prefix = format!("{p}#");
            paths
                .iter()
                .enumerate()
                .find(|(j, q)| {
                    q.starts_with(&prefix) && (want.is_empty() || want.contains(&sigs[*j]))
                })
                .map(|(j, _)| j)
                .or_else(|| index.get(p).copied())
        };
        let mut out = Self::default();
        for e in doc["pairs"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
            let (Some(subject), Some(role), Some(conf)) = (
                e["subject"].as_str(),
                e["role"].as_str(),
                e["confidence"].as_str(),
            ) else {
                continue;
            };
            let fmt = e["format"].as_str().map(|f| vec![f]).unwrap_or_default();
            let Some(si) = find(subject, &fmt) else {
                out.unresolved_subjects += 1;
                continue;
            };
            let (mut partners, mut unresolved) = (Vec::new(), Vec::new());
            for p in e["partner"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
                let Some(p) = p.as_str() else { continue };
                match find(p, role_sigs(role)) {
                    Some(j) => partners.push(j),
                    None => unresolved.push(p.to_string()),
                }
            }
            out.by_subject.entry(si).or_default().push(CodePair {
                role: role.to_string(),
                partners,
                unresolved,
                confidence: conf.to_string(),
                why: e["why"].as_str().unwrap_or("").to_string(),
                sites: e["sites"].as_u64().unwrap_or(0),
            });
        }
        out
    }

    pub fn len(&self) -> usize {
        self.by_subject.values().map(Vec::len).sum()
    }

    /// The code pairing of object `i` for `role`, if any.
    pub fn get(&self, i: usize, role: &str) -> Option<&CodePair> {
        self.by_subject.get(&i)?.iter().find(|c| c.role == role)
    }

    /// Every code pairing of object `i`.
    pub fn of(&self, i: usize) -> &[CodePair] {
        self.by_subject.get(&i).map(Vec::as_slice).unwrap_or(&[])
    }

    fn event(&self, i: usize, role: &str, key: &str, v: Value) {
        let mut ev = self.events.lock().unwrap();
        let e = ev.entry((i, role.to_string())).or_insert_with(|| json!({}));
        e[key] = v;
    }
}

/// Record that the code pairing of `i` for `role` was not used although
/// [`code_override`] allowed it (`reason`).
pub fn code_veto(ctx: &Ctx, i: usize, role: &str, reason: String) {
    ctx.code.event(i, role, "vetoed", json!(reason));
}

/// Name picks a medium-confidence code pairing may replace.
fn weak(how: &str) -> bool {
    matches!(how, "nearest" | "best-fit" | "only" | "group-fit") || how.starts_with("title-")
}

/// The partners a code pairing for `role` puts in place of the name pick `name` (`None`
/// when the name pick stays): all of them for `high`; for `medium` only when the name
/// pick is weak or missing. A pairing with no resolved partner, or (for a single-partner
/// role) several, changes nothing.
pub fn code_override(
    ctx: &Ctx,
    i: usize,
    role: &str,
    name: Option<Pick>,
) -> Option<(Vec<usize>, &'static str)> {
    let c = ctx.code.get(i, role)?;
    ctx.code.event(
        i,
        role,
        "name_pick",
        name.map_or(
            Value::Null,
            |p| json!({"path": ctx.objs[p.idx].path, "how": p.how}),
        ),
    );
    let same = name.is_some_and(|p| c.partners.contains(&p.idx));
    let name = name.map(|p| p.how);
    if c.partners.is_empty() || (role != "models" && c.partners.len() != 1) {
        return None;
    }
    match c.confidence.as_str() {
        // A same-basename name pick gives way only to the strongest code evidence (both
        // files passed to one call); weaker high-confidence sites (same consumer, same
        // block, only loads in the function) also pair files that are merely loaded
        // together.
        "high" if !same && name == Some("basename") && !c.why.starts_with("same-call") => {
            ctx.code.event(
                i,
                role,
                "vetoed",
                json!(format!(
                    "same-basename name pick kept over {} evidence",
                    c.why
                )),
            );
            None
        }
        "high" => Some((c.partners.clone(), "code-high")),
        "medium" if name.is_none_or(weak) => Some((c.partners.clone(), "code-medium")),
        _ => None,
    }
}

/// `pairing.code` for object `i`: each code pairing with its provenance, whether it was
/// applied (the pick used came from it) and whether it agrees with the pick used
/// (`used` maps a role to the row indices picked for it).
pub fn code_notes(ctx: &Ctx, i: usize, used: &[(&str, Option<Value>)]) -> Value {
    let notes: Vec<Value> = ctx
        .code
        .of(i)
        .iter()
        .map(|c| {
            let pick = used.iter().find(|(r, _)| *r == c.role).and_then(|(_, v)| v.as_ref());
            let rows: Vec<u64> = match pick {
                Some(Value::Array(a)) => a.iter().filter_map(|p| p["row"].as_u64()).collect(),
                Some(p) => p["row"].as_u64().into_iter().collect(),
                None => Vec::new(),
            };
            let hows: Vec<&str> = match pick {
                Some(Value::Array(a)) => a.iter().filter_map(|p| p["how"].as_str()).collect(),
                Some(p) => p["how"].as_str().into_iter().collect(),
                None => Vec::new(),
            };
            let partners: Vec<&str> = c.partners.iter().map(|&j| ctx.objs[j].path.as_str()).collect();
            let mut v = json!({
                "role": c.role, "partner": partners, "confidence": c.confidence,
                "why": c.why, "sites": c.sites,
                "applied": hows.iter().any(|h| h.starts_with("code-")),
                "agrees": !rows.is_empty() && c.partners.iter().all(|&j| rows.contains(&(j as u64))),
            });
            if !c.unresolved.is_empty() {
                v["unresolved"] = json!(c.unresolved);
            }
            if let Some(Value::Object(e)) = ctx.code.events.lock().unwrap().get(&(i, c.role.clone())) {
                for (k, x) in e {
                    v[k] = x.clone();
                }
            }
            v
        })
        .collect();
    if notes.is_empty() {
        Value::Null
    } else {
        json!(notes)
    }
}

#[cfg(test)]
mod code_tests {
    use super::*;

    #[test]
    fn code_pairs_resolve_paths_and_split_files() {
        let doc = json!({"pairs": [
            {"subject": "/a/x.NSCR", "format": "NSCR", "role": "characters",
             "partner": ["/a/y.bin"], "confidence": "high", "why": "same-call", "sites": 2},
            {"subject": "/a/x.NSCR", "format": "NSCR", "role": "palette",
             "partner": ["/a/missing.NCLR"], "confidence": "medium"},
            {"subject": "/nowhere.NSCR", "role": "palette", "partner": [], "confidence": "low"},
        ]});
        let paths = ["/a/x.NSCR", "/a/y.bin", "/a/y.bin#0", "/a/y.bin#1"];
        let sigs = ["NSCR", "CONCAT", "NCLR", "NCGR"];
        let c = CodePairs::resolve(&doc, &paths, &sigs);
        assert_eq!(c.len(), 2);
        assert_eq!(c.unresolved_subjects, 1);
        let ch = c.get(0, "characters").unwrap();
        // The split file resolves to its first member of the role's format.
        assert_eq!(ch.partners, vec![3]);
        assert_eq!((ch.why.as_str(), ch.sites), ("same-call", 2));
        let pal = c.get(0, "palette").unwrap();
        assert!(pal.partners.is_empty());
        assert_eq!(pal.unresolved, vec!["/a/missing.NCLR".to_string()]);
    }

    #[test]
    fn medium_code_pairs_replace_only_weak_picks() {
        for (how, weak_pick) in [
            ("nearest", true),
            ("best-fit", true),
            ("only", true),
            ("title-basename", true),
            ("title-fit", true),
            ("basename", false),
            ("prefix", false),
        ] {
            assert_eq!(weak(how), weak_pick, "{how}");
        }
    }
}
