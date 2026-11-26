//! Text-likelihood scoring and encoding detection.
//!
//! A buffer is decoded under each candidate encoding; maximal runs of printable
//! characters are kept when they are at least [`MIN_RUN`] characters long and their mean
//! character weight is at least [`MIN_QUALITY`]. The score of an encoding is the share of
//! the buffer's bytes inside kept runs ("coverage"). Weights favour what real game text
//! is made of (ASCII letters, kana, CJK punctuation, accented Latin) over what random
//! bytes decode to (kanji level 2, Hangul, symbols), so binary data scores low under
//! every encoding while text scores high under the right one.
//!
//! Besides the fixed encodings, a font's own glyph order can serve as the encoding
//! ([`GlyphTable`]): 8- or 16-bit units are glyph indices, decoded to the character the
//! font maps to that glyph. Titles that store text as glyph indices only score under
//! their own font.
#[allow(unused_imports)]
use crate::prelude::*;
use crate::encoding::{decode_char, Decoded, TextEncoding};

/// Shortest run of printable characters that counts when it ends in a zero unit (a
/// terminated string) or at the end of the buffer.
pub const MIN_RUN: usize = 4;
/// Shortest run that counts without a terminator.
pub const MIN_OPEN_RUN: usize = 10;
/// Mean character weight a run needs.
pub const MIN_QUALITY: f32 = 0.7;
/// Share of "core" characters a run needs (see [`core_weight`]).
pub const MIN_CORE: f32 = 0.5;

/// How much a character counts as core text: ASCII letters, digits, space and line
/// breaks, kana, CJK punctuation and full-width letters count 1; ideographs and Hangul
/// count 0.5; everything else 0. Random bytes rarely reach [`MIN_CORE`].
pub fn core_weight(c: char) -> f32 {
    match c as u32 {
        0x0A | 0x0D | 0x20 | 0x30..=0x39 | 0x41..=0x5A | 0x61..=0x7A => 1.0,
        0x3000..=0x3002 | 0x300C..=0x300F | 0x3041..=0x3096 | 0x30A1..=0x30FC => 1.0,
        0xFF10..=0xFF19 | 0xFF21..=0xFF3A | 0xFF41..=0xFF5A => 1.0,
        0x4E00..=0x9FFF | 0xAC00..=0xD7A3 => 0.5,
        _ => 0.0,
    }
}

/// Weight of a character as text evidence; `None` = not printable (ends a run).
pub fn char_weight(c: char) -> Option<f32> {
    let u = c as u32;
    Some(match u {
        0x0A | 0x0D | 0x09 => 0.9,
        0x20 => 1.0,
        0x30..=0x39 | 0x41..=0x5A | 0x61..=0x7A => 1.0,
        0x21..=0x7E => 0.6,
        0xC0..=0xFF if u != 0xD7 && u != 0xF7 => 0.8,
        0xA0..=0xBF | 0xD7 | 0xF7 => 0.3,
        0x152 | 0x153 | 0x160 | 0x161 | 0x178 | 0x17D | 0x17E => 0.6,
        0x2013 | 0x2014 | 0x2018 | 0x2019 | 0x201C | 0x201D | 0x2026 | 0x20AC => 0.6,
        0x3000..=0x303F | 0x3041..=0x3096 | 0x309B..=0x30FF => 1.0,
        0xFF01..=0xFF5E => 0.9,
        0xFF61..=0xFF9F => 0.5,
        0x4E00..=0x9FFF => 0.6,
        0xAC00..=0xD7A3 => 0.6,
        0x0370..=0x04FF | 0x2000..=0x2BFF => 0.3,
        0x00..=0x1F | 0x7F..=0x9F => return None,
        0xE000..=0xF8FF | 0xFFF0..=0xFFFF => return None,
        _ => 0.2,
    })
}

/// True if a decoded string reads as text. All of:
/// - every character printable; mean [`char_weight`] at least [`MIN_QUALITY`] and mean
///   [`core_weight`] at least [`MIN_CORE`] (strings under [`MIN_RUN`] characters must be
///   all core);
/// - diverse: no character over a third of the string, at least min(4, n/2) distinct,
///   at most 30% of characters one above the previous or the one before (tile maps and
///   index ramps);
/// - kanji-heavy strings (over a quarter) contain kana or CJK punctuation;
/// - Latin strings of 10+ characters that are mostly letters have a separator (space,
///   line break or punctuation) per 24 characters and 15-70% vowels among letters;
/// - at most a quarter of the characters are accented Latin / CP1252 extras, and at
///   most 15% of adjacent pairs switch between unrelated scripts (Latin letters,
///   half-width katakana, full-width CJK; kana↔kanji switches are normal and not
///   counted).
pub fn text_like(chars: &[char]) -> bool {
    let n = chars.len();
    if n == 0 {
        return false;
    }
    let (mut w, mut k) = (0f32, 0f32);
    let (mut kanji, mut kana, mut letters, mut vowels, mut seps, mut steps) =
        (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut high_latin, mut switches, mut last_script) = (0usize, 0usize, 0u8);
    for (i, &c) in chars.iter().enumerate() {
        match char_weight(c) {
            Some(x) => w += x,
            None => return false,
        }
        k += core_weight(c);
        let u = c as u32;
        match u {
            0x4E00..=0x9FFF => kanji += 1,
            0x3000..=0x30FF => kana += 1,
            0x80..=0x24F | 0x2013..=0x20AC => high_latin += 1,
            _ => {}
        }
        // 1 Latin letter, 3 half-width katakana, 4 full-width CJK.
        let script = match u {
            0x41..=0x5A | 0x61..=0x7A | 0xC0..=0x24F => 1,
            0xFF61..=0xFF9F => 3,
            0x3000..=0x9FFF | 0xFF01..=0xFF5E => 4,
            _ => 0,
        };
        if script != 0 {
            if last_script != 0 && script != last_script {
                switches += 1;
            }
            last_script = script;
        }
        if c.is_alphabetic() && u < 0x250 {
            letters += 1;
            if "aeiouyAEIOUYàáâäèéêëìíîïòóôöùúûüÀÁÂÄÈÉÊËÌÍÎÏÒÓÔÖÙÚÛÜ".contains(c)
            {
                vowels += 1;
            }
        } else if u < 0x80 && !c.is_ascii_alphanumeric()
            || u == 0x3000
            || u == 0x3001
            || u == 0x3002
        {
            seps += 1;
        }
        let prev = |d: usize| i.checked_sub(d).map(|j| chars[j] as u32);
        if prev(1) == Some(u.wrapping_sub(1)) || prev(2) == Some(u.wrapping_sub(1)) {
            steps += 1;
        }
    }
    if n < MIN_RUN {
        return k >= n as f32;
    }
    let mut sorted = chars.to_vec();
    sorted.sort_unstable();
    let (mut top, mut distinct, mut i) = (0, 0, 0);
    while i < n {
        let j = sorted[i..].iter().take_while(|&&c| c == sorted[i]).count();
        top = top.max(j);
        distinct += 1;
        i += j;
    }
    if w / (n as f32) < MIN_QUALITY || k / (n as f32) < MIN_CORE {
        return false;
    }
    if top * 3 > n + 2 || distinct < 4.min(n / 2) || steps * 10 > n * 3 {
        return false;
    }
    if kanji * 4 > n && kana == 0 {
        return false;
    }
    if high_latin * 4 > n || switches * 100 > n * 15 {
        return false;
    }
    if n >= 10
        && letters * 2 >= n
        && (seps * 24 < n || vowels * 100 < letters * 15 || vowels * 100 > letters * 70)
    {
        return false;
    }
    true
}

/// A unit → character table (a font's glyph order).
#[derive(Debug, Clone)]
pub struct GlyphTable {
    /// Bytes per unit: 1 or 2 (little endian).
    pub unit: usize,
    pub chars: Vec<Option<char>>,
}

impl GlyphTable {
    /// Glyph index → character for every glyph of `font` that a code maps to (first code
    /// wins). Shift_JIS codes are decoded through CP932. `unit` is 2 unless the font
    /// has at most 256 glyphs.
    pub fn from_font(font: &nds_font::Font) -> GlyphTable {
        let n = font.glyphs().glyph_count();
        let mut chars = vec![None; n];
        let enc = font.encoding();
        for (code, idx) in font.mapping() {
            let Some(slot) = chars.get_mut(idx as usize) else {
                continue;
            };
            if slot.is_some() {
                continue;
            }
            *slot = match enc {
                nds_font::Encoding::ShiftJis if code > 0xFF => {
                    formatkit_core::text::decode_cp932_pair((code >> 8) as u8, code as u8)
                }
                nds_font::Encoding::ShiftJis if (0xA1..=0xDF).contains(&code) => {
                    char::from_u32(0xFF61 + code as u32 - 0xA1)
                }
                _ => nds_font::code_to_char(enc, code),
            };
        }
        GlyphTable {
            unit: if n <= 256 { 1 } else { 2 },
            chars,
        }
    }

    fn decode(&self, b: &[u8], pos: usize) -> Option<Decoded> {
        let v = match self.unit {
            1 => *b.get(pos)? as usize,
            _ => u16::from_le_bytes([*b.get(pos)?, *b.get(pos + 1)?]) as usize,
        };
        Some(match self.chars.get(v).copied().flatten() {
            Some(c) => Decoded::Char(c, self.unit),
            None => Decoded::Invalid(self.unit),
        })
    }

    /// Decode a buffer of glyph indices (unmapped units become U+FFFD).
    pub fn decode_lossy(&self, b: &[u8]) -> String {
        let mut s = String::new();
        let mut i = 0;
        while let Some(d) = self.decode(b, i) {
            match d {
                Decoded::Char(c, _) => s.push(c),
                Decoded::Invalid(_) => s.push('\u{FFFD}'),
            }
            i += self.unit;
        }
        s
    }
}

/// What a buffer is decoded with.
#[derive(Debug, Clone, Copy)]
pub enum Candidate<'a> {
    Encoding(TextEncoding),
    Glyphs(&'a GlyphTable),
}

impl Candidate<'_> {
    fn unit(&self) -> usize {
        match self {
            Candidate::Encoding(e) => e.unit(),
            Candidate::Glyphs(g) => g.unit,
        }
    }
    fn decode(&self, b: &[u8], pos: usize) -> Option<Decoded> {
        match self {
            Candidate::Encoding(e) => decode_char(*e, b, pos),
            Candidate::Glyphs(g) => g.decode(b, pos),
        }
    }
}

/// One kept run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    pub start: usize,
    pub end: usize,
    pub chars: usize,
    pub ascii_only: bool,
}

/// Kept runs of `data` under `cand`, starting at byte `align`: maximal stretches of
/// printable characters that pass [`text_like`] and are at least [`MIN_OPEN_RUN`]
/// characters long, or [`MIN_RUN`] when followed by a zero unit or the buffer end.
pub fn runs(cand: Candidate<'_>, data: &[u8], align: usize) -> Vec<Run> {
    let mut out = Vec::new();
    let unit = cand.unit();
    let mut i = align;
    let mut start = i;
    let mut chars: Vec<char> = Vec::new();
    let close = |out: &mut Vec<Run>, chars: &mut Vec<char>, start: usize, end: usize| {
        let n = chars.len();
        let terminated = end + unit > data.len() || data[end..end + unit].iter().all(|&b| b == 0);
        if (n >= MIN_OPEN_RUN || (n >= MIN_RUN && terminated)) && text_like(chars) {
            out.push(Run {
                start,
                end,
                chars: n,
                ascii_only: chars.iter().all(|c| c.is_ascii()),
            });
        }
        chars.clear();
    };
    while let Some(d) = cand.decode(data, i) {
        match d {
            Decoded::Char(c, _) if char_weight(c).is_some() => {
                if chars.is_empty() {
                    start = i;
                }
                chars.push(c);
            }
            _ => close(&mut out, &mut chars, start, i),
        }
        i += d.len().max(unit);
    }
    close(&mut out, &mut chars, start, i.min(data.len()));
    out
}

/// Score of one candidate.
#[derive(Debug, Clone, PartialEq)]
pub struct Score {
    pub name: String,
    /// Share of bytes inside kept runs.
    pub coverage: f32,
    pub runs: usize,
    pub chars: usize,
    /// Every kept run is pure ASCII.
    pub ascii_only: bool,
}

fn score_with(name: String, cand: Candidate<'_>, data: &[u8]) -> Score {
    let mut best: Option<(usize, Vec<Run>)> = None;
    for align in 0..cand.unit() {
        let r = runs(cand, data, align);
        let cov: usize = r.iter().map(|x| x.end - x.start).sum();
        if best.as_ref().is_none_or(|b| cov > b.0) {
            best = Some((cov, r));
        }
    }
    let (cov, r) = best.unwrap_or((0, Vec::new()));
    Score {
        name,
        coverage: if data.is_empty() {
            0.0
        } else {
            cov as f32 / data.len() as f32
        },
        runs: r.len(),
        chars: r.iter().map(|x| x.chars).sum(),
        ascii_only: r.iter().all(|x| x.ascii_only),
    }
}

/// Score `data` under one encoding.
pub fn score(enc: TextEncoding, data: &[u8]) -> Score {
    score_with(enc.name().to_string(), Candidate::Encoding(enc), data)
}

/// Score `data` under a glyph table, against a null model: the same table with its
/// characters rotated by a third of the glyph count scores binary data about as well as
/// the real order, but not real text. The coverage is kept only when it exceeds twice the
/// null coverage plus 0.05; otherwise it is reported as 0.
pub fn score_glyphs(name: &str, table: &GlyphTable, data: &[u8]) -> Score {
    let mut s = score_with(name.to_string(), Candidate::Glyphs(table), data);
    if s.coverage > 0.0 && !table.chars.is_empty() {
        let mut rot = table.chars.clone();
        rot.rotate_left(table.chars.len() / 3);
        let null = GlyphTable {
            unit: table.unit,
            chars: rot,
        };
        let n = score_with(String::new(), Candidate::Glyphs(&null), data);
        if s.coverage <= 2.0 * n.coverage + 0.05 {
            s.coverage = 0.0;
            s.runs = 0;
            s.chars = 0;
        }
    }
    s
}

/// Result of [`detect`].
#[derive(Debug, Clone)]
pub struct Detection {
    /// Every candidate's score, fixed encodings first, then glyph tables.
    pub scores: Vec<Score>,
    /// Best candidate name (`ascii` when the best single-byte reading is pure ASCII),
    /// or `None` when nothing reaches `min_coverage`.
    pub best: Option<String>,
    pub best_coverage: f32,
}

/// Score `data` under every fixed encoding and the given glyph tables and pick the best.
/// A later candidate must beat an earlier one by more than 0.02 coverage, so ties go to
/// UTF-8, then Shift_JIS, then CP1252 (strictest first), then UTF-16, then glyph tables.
pub fn detect(data: &[u8], glyphs: &[(String, GlyphTable)], min_coverage: f32) -> Detection {
    let mut scores: Vec<Score> = [
        TextEncoding::Utf8,
        TextEncoding::ShiftJis,
        TextEncoding::Cp1252,
        TextEncoding::Utf16Le,
        TextEncoding::Utf16Be,
    ]
    .into_iter()
    .map(|e| score(e, data))
    .collect();
    for (n, g) in glyphs {
        scores.push(score_glyphs(n, g, data));
    }
    let mut best: Option<&Score> = None;
    for s in &scores {
        if best.is_none_or(|b| s.coverage > b.coverage + 0.02) {
            best = Some(s);
        }
    }
    let best_coverage = best.map(|b| b.coverage).unwrap_or(0.0);
    let best = best.filter(|b| b.coverage >= min_coverage).map(|b| {
        let single = matches!(b.name.as_str(), "utf-8" | "shift_jis" | "cp1252");
        if single && b.ascii_only {
            "ascii".to_string()
        } else {
            b.name.clone()
        }
    });
    Detection {
        scores,
        best,
        best_coverage,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn picks_the_right_encoding() {
        let sjis = [
            0x82, 0xB1, 0x82, 0xF1, 0x82, 0xC9, 0x82, 0xBF, 0x82, 0xCD, 0x81, 0x41, 0x90, 0xA2,
            0x8A, 0x45, 0x81, 0x42, 0,
        ];
        assert_eq!(detect(&sjis, &[], 0.5).best.as_deref(), Some("shift_jis"));
        let u16: Vec<u8> = "Hello world\0"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(detect(&u16, &[], 0.5).best.as_deref(), Some("utf-16le"));
        assert_eq!(
            detect(b"Hello world, plain\0", &[], 0.5).best.as_deref(),
            Some("ascii")
        );
        let cp = b"\xa1Qu\xe9 tal, se\xf1or!\0";
        assert_eq!(detect(cp, &[], 0.5).best.as_deref(), Some("cp1252"));
        let utf8 = "¿Qué tal, señor?\0".as_bytes();
        assert_eq!(detect(utf8, &[], 0.5).best.as_deref(), Some("utf-8"));
        // Pseudo-random bytes score low.
        let mut x = 0x1234_5678u32;
        let noise: Vec<u8> = (0..4096)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        let d = detect(&noise, &[], 0.5);
        assert!(d.best.is_none(), "{:?}", d.scores);
        assert!(d.best_coverage < 0.2, "{:?}", d.scores);
    }
}
