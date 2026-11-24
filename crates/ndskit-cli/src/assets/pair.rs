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
            "only" | "prefix" | "title-basename" => "medium",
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
