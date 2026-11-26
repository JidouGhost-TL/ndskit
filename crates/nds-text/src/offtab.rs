//! Offset-table string files: a header, a table of 16- or 32-bit offsets, and a pool of
//! zero-terminated strings. Most engine text containers in the corpus are variations of
//! this (corpus-derived; no official documentation covers engine formats).
//!
//! A [`Layout`] says where the table starts, how wide its entries are, what the offsets
//! are relative to, and which header fields hold the entry count, the table end or the
//! file size. [`OffsetTable::detect`] infers a layout from a file; [`OffsetTable::parse`]
//! applies a known one strictly. The header, the pool and any bytes the strings do not
//! cover are kept verbatim, so [`OffsetTable::to_bytes`] is byte-identical, and
//! [`OffsetTable::set_strings`] rebuilds the pool after edits (unique strings in their
//! original pool order, the original tail after the last string kept, offsets, count
//! and size fields rewritten).
#[allow(unused_imports)]
use crate::prelude::*;
use crate::detect::text_like;
use crate::encoding::{unit_at, TextEncoding};
use crate::message::{Codec, Message, TagStyle};
use formatkit_core::{Error, Result};

/// Largest header searched by [`OffsetTable::detect`].
pub const MAX_HEADER: usize = 64;
/// Largest entry count accepted.
pub const MAX_ENTRIES: usize = 1 << 20;

/// What offsets are relative to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Base {
    File,
    TableStart,
    TableEnd,
}

/// A header field and what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// Number of entries.
    Entries { pos: usize, width: usize },
    /// Table size in bytes.
    TableBytes { pos: usize, width: usize },
    /// Absolute offset of the table end (= pool start).
    TableEnd { pos: usize, width: usize },
    /// Whole file size.
    FileSize { pos: usize, width: usize },
    /// Pool size (file size minus table end).
    PoolSize { pos: usize, width: usize },
}

impl Field {
    fn pos_width(self) -> (usize, usize) {
        match self {
            Field::Entries { pos, width }
            | Field::TableBytes { pos, width }
            | Field::TableEnd { pos, width }
            | Field::FileSize { pos, width }
            | Field::PoolSize { pos, width } => (pos, width),
        }
    }
}

/// Structure of an offset-table file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Layout {
    /// Byte offset of the first entry (= header size).
    pub table: usize,
    /// Entry width: 2 or 4.
    pub width: usize,
    pub base: Base,
    /// Header fields that describe the table (one of them gives the count, unless the
    /// count is implied by the first string starting at the table end).
    pub fields: Vec<Field>,
    pub encoding: TextEncoding,
}

/// A parsed offset-table file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffsetTable {
    pub layout: Layout,
    pub header: Vec<u8>,
    pub offsets: Vec<u32>,
    /// Bytes from the table end to the end of the file.
    pub pool: Vec<u8>,
}

fn rd(d: &[u8], pos: usize, w: usize) -> Option<u32> {
    Some(match w {
        4 => u32::from_le_bytes(d.get(pos..pos + 4)?.try_into().ok()?),
        2 => u16::from_le_bytes(d.get(pos..pos + 2)?.try_into().ok()?) as u32,
        _ => return None,
    })
}

fn wr(d: &mut [u8], pos: usize, w: usize, v: u32) -> Result<()> {
    let s = d
        .get_mut(pos..pos + w)
        .ok_or(Error::Malformed("field outside header".into()))?;
    match w {
        4 => s.copy_from_slice(&v.to_le_bytes()),
        _ => s.copy_from_slice(
            &u16::try_from(v)
                .map_err(|_| Error::InvalidField {
                    what: "16-bit field overflow",
                    value: v as u64,
                })?
                .to_le_bytes(),
        ),
    }
    Ok(())
}

impl Layout {
    fn base_of(&self, count: usize) -> usize {
        match self.base {
            Base::File => 0,
            Base::TableStart => self.table,
            Base::TableEnd => self.table + count * self.width,
        }
    }

    /// Entry count from the header fields, if one gives it.
    fn count_from_fields(&self, d: &[u8]) -> Option<usize> {
        for f in &self.fields {
            let (p, w) = f.pos_width();
            let v = rd(d, p, w)? as usize;
            match f {
                Field::Entries { .. } => return Some(v),
                Field::TableBytes { .. } if v.is_multiple_of(self.width) => {
                    return Some(v / self.width)
                }
                Field::TableEnd { .. } if v >= self.table => {
                    return Some((v - self.table) / self.width)
                }
                _ => {}
            }
        }
        None
    }

    /// Field value for a file with `count` entries and `len` bytes.
    fn field_value(&self, f: Field, count: usize, len: usize) -> u32 {
        let end = self.table + count * self.width;
        (match f {
            Field::Entries { .. } => count,
            Field::TableBytes { .. } => count * self.width,
            Field::TableEnd { .. } => end,
            Field::FileSize { .. } => len,
            Field::PoolSize { .. } => len - end,
        }) as u32
    }
}

/// `(bytes incl. terminator, decoded)` of the string at `o`, if it is a plausible string
/// (empty, or text by [`text_like`]).
fn string_at(enc: TextEncoding, d: &[u8], o: usize) -> Option<(usize, Message)> {
    let codec = Codec::new(enc, TagStyle::None);
    let (m, n) = codec.decode_terminated(d, o).ok()?;
    if n > 1 << 16 {
        return None;
    }
    Some((n, m))
}

impl OffsetTable {
    /// Strict parse with a known layout.
    pub fn parse(data: &[u8], layout: &Layout) -> Result<Self> {
        let w = layout.width;
        let count = match layout.count_from_fields(data) {
            Some(c) => c,
            None if layout.base == Base::TableEnd => {
                return Err(Error::Malformed(
                    "table-end-relative offsets need a count field".into(),
                ))
            }
            None => {
                // Implied: the lowest target is the table end.
                let mut c = 0usize;
                loop {
                    let p = layout.table + c * w;
                    let v = rd(data, p, w).ok_or(Error::Truncated {
                        offset: p,
                        needed: w,
                        available: data.len().saturating_sub(p),
                    })? as usize;
                    c += 1;
                    let end = layout.table + c * w;
                    if layout.base_of(c) + v == end || c > MAX_ENTRIES {
                        break;
                    }
                }
                c
            }
        };
        if count > MAX_ENTRIES {
            return Err(Error::ResourceLimit {
                resource: "entries",
                requested: count as u64,
                limit: MAX_ENTRIES as u64,
            });
        }
        let end = layout.table + count * w;
        if end > data.len() {
            return Err(Error::Truncated {
                offset: layout.table,
                needed: count * w,
                available: data.len().saturating_sub(layout.table),
            });
        }
        for &f in &layout.fields {
            let (p, fw) = f.pos_width();
            let v = rd(data, p, fw).ok_or(Error::Malformed("field outside file".into()))?;
            if v != layout.field_value(f, count, data.len()) {
                return Err(Error::InvalidField {
                    what: "header field",
                    value: v as u64,
                });
            }
        }
        let offsets: Vec<u32> = (0..count)
            .map(|i| rd(data, layout.table + i * w, w).unwrap_or(0))
            .collect();
        let base = layout.base_of(count);
        for (i, &o) in offsets.iter().enumerate() {
            let t = base + o as usize;
            if t < end || t >= data.len() {
                return Err(Error::Malformed(format!(
                    "entry {i}: target {t:#x} outside the pool"
                )));
            }
            string_at(layout.encoding, data, t)
                .ok_or_else(|| Error::Malformed(format!("entry {i}: no string at {t:#x}")))?;
        }
        Ok(OffsetTable {
            layout: layout.clone(),
            header: data[..layout.table].to_vec(),
            offsets,
            pool: data[end..].to_vec(),
        })
    }

    /// Infer a layout. Candidates: tables starting at 0..=[`MAX_HEADER`] (aligned to the
    /// entry width), offsets relative to the file, the table start or the table end, the
    /// count given by a header field or implied by the first string starting at the table
    /// end. A candidate needs at least `min_entries` entries, every target a string
    /// starting after a zero unit or at the pool start, and at least half of them
    /// non-empty text. The candidate covering the most string bytes (strings with
    /// undecodable bytes not counted) wins, then the one with more matching header
    /// fields, then the smaller header; header fields that match the file (count, table size, table end, file
    /// size, pool size) are recorded so edits can update them.
    pub fn detect(data: &[u8], encodings: &[TextEncoding], min_entries: usize) -> Option<Self> {
        let mut best: Option<((usize, usize), OffsetTable)> = None;
        for &enc in encodings {
            for width in [4usize, 2] {
                for table in (0..=MAX_HEADER.min(data.len())).step_by(width) {
                    for base in [Base::TableEnd, Base::TableStart, Base::File] {
                        let counts = candidate_counts(data, table, width, base);
                        for count in counts {
                            if count < min_entries {
                                continue;
                            }
                            let Some(cov) = check(data, table, width, base, count, enc) else {
                                continue;
                            };
                            let fields = header_fields(data, table, width, count);
                            let score = (cov, fields.len());
                            if best.as_ref().is_some_and(|b| b.0 >= score) {
                                continue;
                            }
                            let layout = Layout {
                                table,
                                width,
                                base,
                                fields,
                                encoding: enc,
                            };
                            if let Ok(t) = OffsetTable::parse(data, &layout) {
                                if t.offsets.len() == count {
                                    best = Some((score, t));
                                }
                            }
                        }
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Byte-identical write.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.header.clone();
        for &o in &self.offsets {
            match self.layout.width {
                4 => out.extend_from_slice(&o.to_le_bytes()),
                _ => out.extend_from_slice(&(o as u16).to_le_bytes()),
            }
        }
        out.extend_from_slice(&self.pool);
        out
    }

    fn table_end(&self) -> usize {
        self.layout.table + self.offsets.len() * self.layout.width
    }

    /// Absolute target of each entry.
    pub fn targets(&self) -> Vec<usize> {
        let b = self.layout.base_of(self.offsets.len());
        self.offsets.iter().map(|&o| b + o as usize).collect()
    }

    /// Decoded strings, one per entry.
    pub fn strings(&self) -> Vec<Message> {
        let data = self.to_bytes();
        self.targets()
            .iter()
            .map(|&t| {
                string_at(self.layout.encoding, &data, t)
                    .map(|x| x.1)
                    .unwrap_or_default()
            })
            .collect()
    }

    /// Replace the strings (same count) and rebuild the pool: unique strings in the order
    /// their originals appear in the pool (entries that shared a string share it again
    /// only if their new texts are equal), followed by the original bytes after the last
    /// original string. Offsets and header fields are rewritten.
    pub fn set_strings(&mut self, strings: &[Message]) -> Result<()> {
        if strings.len() != self.offsets.len() {
            return Err(Error::InvalidField {
                what: "string count",
                value: strings.len() as u64,
            });
        }
        let enc = self.layout.encoding;
        let codec = Codec::new(enc, TagStyle::None);
        let data = self.to_bytes();
        let end = self.table_end();
        let targets = self.targets();
        let mut last_end = end;
        for &t in &targets {
            if let Some((n, _)) = string_at(enc, &data, t) {
                last_end = last_end.max(t + n);
            }
        }
        // Bytes before the first string (between table end and lowest target) are kept.
        let lowest = targets.iter().copied().min().unwrap_or(end);
        let prefix = data[end..lowest.max(end)].to_vec();
        let tail = data[last_end.min(data.len())..].to_vec();
        let mut order: Vec<usize> = (0..strings.len()).collect();
        order.sort_by_key(|&i| (targets[i], i));
        let mut pool = prefix;
        let mut placed: Vec<(Vec<u8>, usize)> = Vec::new();
        let mut new_targets = vec![0usize; strings.len()];
        for i in order {
            let bytes = codec.encode_terminated(&strings[i])?;
            let pos = match placed.iter().find(|p| p.0 == bytes) {
                Some(p) => p.1,
                None => {
                    let p = end + pool.len();
                    pool.extend_from_slice(&bytes);
                    placed.push((bytes, p));
                    p
                }
            };
            new_targets[i] = pos;
        }
        pool.extend_from_slice(&tail);
        let base = self.layout.base_of(self.offsets.len());
        for (o, t) in self.offsets.iter_mut().zip(&new_targets) {
            *o = (t - base) as u32;
        }
        let len = end + pool.len();
        let count = self.offsets.len();
        for &f in &self.layout.fields {
            let (p, w) = f.pos_width();
            let v = self.layout.field_value(f, count, len);
            wr(&mut self.header, p, w, v)?;
        }
        self.pool = pool;
        Ok(())
    }
}

fn candidate_counts(d: &[u8], table: usize, width: usize, base: Base) -> Vec<usize> {
    let mut out = Vec::new();
    // Header fields.
    for w in [4usize, 2] {
        for p in (0..table).step_by(w) {
            let Some(v) = rd(d, p, w) else { continue };
            let v = v as usize;
            if v > 0 && v <= MAX_ENTRIES {
                out.push(v);
                if v.is_multiple_of(width) {
                    out.push(v / width);
                }
                if v > table && (v - table).is_multiple_of(width) {
                    out.push((v - table) / width);
                }
            }
        }
    }
    // Implied by the lowest target being the table end (absolute offsets only; with
    // table-end-relative offsets the count must come from a field).
    if base == Base::TableEnd {
        out.sort_unstable();
        out.dedup();
        return out;
    }
    let mut c = 0usize;
    let mut min_target = usize::MAX;
    while c < MAX_ENTRIES {
        let Some(v) = rd(d, table + c * width, width) else {
            break;
        };
        c += 1;
        let b = match base {
            Base::File => 0,
            Base::TableStart => table,
            Base::TableEnd => table + c * width,
        };
        let t = b + v as usize;
        min_target = min_target.min(t);
        if t == table + c * width {
            out.push(c);
            break;
        }
        if t < table + c * width || t >= d.len() || min_target < table + c * width {
            break;
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Bytes of string data covered, if every target is a string (after a zero unit or at
/// the table end) and at least half are non-empty text.
///
/// Bounded: every target is checked structurally before any string is decoded, and each
/// distinct target is decoded once. Distinct targets start after distinct zero units, so
/// their strings do not overlap and one call decodes at most the file once (a table of
/// many equal entries over long unterminated text used to decode it once per entry).
fn check(
    d: &[u8],
    table: usize,
    width: usize,
    base: Base,
    count: usize,
    enc: TextEncoding,
) -> Option<usize> {
    let end = table.checked_add(count.checked_mul(width)?)?;
    if end > d.len() {
        return None;
    }
    let b = match base {
        Base::File => 0,
        Base::TableStart => table,
        Base::TableEnd => end,
    };
    let u = enc.unit();
    // Cheap structural checks on every target first; strings are decoded only when the
    // whole table points at plausible string starts.
    let mut targets = Vec::with_capacity(count);
    for i in 0..count {
        let t = b + rd(d, table + i * width, width)? as usize;
        if t < end || t >= d.len() || !(t - end).is_multiple_of(u) {
            return None;
        }
        if t != end && unit_at(enc, d, t - u)? != 0 {
            return None;
        }
        targets.push(t);
    }
    // Each distinct target is decoded once: `(bytes, raw, chars, text-like)`.
    let mut memo: HashMap<usize, (usize, bool, usize, bool)> =
        HashMap::new();
    let mut cov = 0;
    let (mut text, mut other, mut text_chars) = (0usize, 0usize, 0usize);
    let mut distinct_text = 0usize;
    for &t in &targets {
        let first = !memo.contains_key(&t);
        if first {
            let (n, m) = string_at(enc, d, t)?;
            let raw = m
                .segments
                .iter()
                .any(|s| matches!(s, crate::message::Segment::Raw(_)));
            let chars: Vec<char> = m.plain().chars().collect();
            let is_text = !raw && !chars.is_empty() && text_like(&chars);
            memo.insert(t, (n, raw, chars.len(), is_text));
        }
        let (n, raw, nchars, is_text) = memo[&t];
        if raw {
            other += 1;
        } else if nchars > 0 {
            if is_text {
                text += 1;
                text_chars += nchars;
            } else {
                other += 1;
            }
        }
        if first && !raw {
            cov += n;
            if nchars > 0 {
                distinct_text += 1;
            }
        }
    }
    // At least 40% of the entries are text, at most half of the non-empty ones are not,
    // and the text averages at least 3 characters per entry.
    // At least half the entries (and at least three) lead to distinct non-empty strings.
    (text * 5 >= count * 2
        && other <= text
        && text_chars >= 3 * count
        && distinct_text * 2 >= count
        && distinct_text >= 3.min(count))
    .then_some(cov)
}

fn header_fields(d: &[u8], table: usize, width: usize, count: usize) -> Vec<Field> {
    let end = table + count * width;
    let mut out = Vec::new();
    let mut p = 0;
    while p + 2 <= table {
        let mut found = None;
        for w in [4usize, 2] {
            if p % w != 0 || p + w > table {
                continue;
            }
            let Some(v) = rd(d, p, w) else { continue };
            let v = v as usize;
            let f = if v == count {
                Some(Field::Entries { pos: p, width: w })
            } else if v == count * width {
                Some(Field::TableBytes { pos: p, width: w })
            } else if v == end {
                Some(Field::TableEnd { pos: p, width: w })
            } else if v == d.len() {
                Some(Field::FileSize { pos: p, width: w })
            } else if v == d.len() - end && v > 0 {
                Some(Field::PoolSize { pos: p, width: w })
            } else {
                None
            };
            // Prefer the 32-bit reading; a 16-bit match only when the high half is
            // something else.
            if f.is_some() {
                found = f.map(|f| (f, w));
                break;
            }
        }
        match found {
            Some((f, w)) => {
                out.push(f);
                p += w;
            }
            None => p += 2,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    fn build(header_magic: bool) -> Vec<u8> {
        let words = ["Start", "Options", "Quit game", "Continue"];
        let mut pool = Vec::new();
        let mut offs = Vec::new();
        for w in words {
            offs.push(pool.len() as u32);
            pool.extend_from_slice(w.as_bytes());
            pool.push(0);
        }
        while pool.len() % 4 != 0 {
            pool.push(0);
        }
        let mut d = Vec::new();
        if header_magic {
            d.extend_from_slice(b"TXT!");
        }
        d.extend_from_slice(&(words.len() as u32).to_le_bytes());
        for o in offs {
            d.extend_from_slice(&o.to_le_bytes());
        }
        d.extend_from_slice(&pool);
        d
    }

    #[test]
    fn detect_rejects_repeated_entries_over_long_text_quickly() {
        // A text map: digit/space pairs (every u16 the same) with almost no zero bytes.
        let mut d = vec![0u8, 0xE4, 0x58, 0];
        for _ in 0..(1 << 15) {
            d.extend_from_slice(b"0 ");
        }
        d.push(0);
        let encs = [
            TextEncoding::Utf8,
            TextEncoding::Cp1252,
            TextEncoding::Utf16Le,
        ];
        let t0 = std::time::Instant::now();
        assert!(OffsetTable::detect(&d, &encs, 3).is_none());
        assert!(t0.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn detect_roundtrip_edit() {
        for magic in [false, true] {
            let d = build(magic);
            let t = OffsetTable::detect(&d, &[TextEncoding::Utf8], 2).expect("detect");
            assert_eq!(t.to_bytes(), d);
            assert_eq!(t.offsets.len(), 4);
            assert_eq!(t.layout.base, Base::TableEnd);
            let mut s = t.strings();
            assert_eq!(s[2].plain(), "Quit game");
            s[1] = Message::from_escaped("Settings and more").unwrap();
            let mut e = t.clone();
            e.set_strings(&s).unwrap();
            let r = OffsetTable::parse(&e.to_bytes(), &t.layout).unwrap();
            assert_eq!(r.strings()[1].plain(), "Settings and more");
            assert_eq!(r.strings()[3].plain(), "Continue");
        }
    }
}
