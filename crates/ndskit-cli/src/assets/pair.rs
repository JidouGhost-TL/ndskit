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
            "only" | "prefix" => "medium",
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
