//! String-table finder: runs of pointers (or offsets) that each lead to a terminated
//! string, in raw data files and in decompressed ARM9 / overlay images.
//!
//! Entries are 32-bit (or 16-bit) little-endian values at their natural alignment. A
//! value `v` resolves to a buffer offset under one of three addressing modes:
//! - [`Addressing::File`]: `v` is the offset from the buffer start;
//! - [`Addressing::Table`]: `v` is the offset from the first entry of the table;
//! - [`Addressing::Absolute`]: `v - base` (a code image's load address, e.g. the ARM9
//!   RAM address from the ROM header or an overlay's RAM address).
//!
//! A target is a string when it starts at the buffer start, right after a zero unit or
//! right after the table itself (a pool that follows its table), and the units from it up to a zero unit (at most [`MAX_STRING`] bytes) read as text
//! by [`crate::detect::text_like`]; empty strings count as valid entries but not as
//! text. A table is a maximal run of valid entries with at least `min_entries` entries,
//! at least half of them non-empty and distinct, none pointing into the table itself.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::detect::text_like;
use crate::encoding::{decode_char, unit_at, Decoded, TextEncoding};
use crate::message::{Codec, Message, TagStyle};

/// Longest string followed.
pub const MAX_STRING: usize = 4096;
/// Longest table reported.
pub const MAX_ENTRIES: usize = 65536;

/// How entry values resolve to buffer offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Addressing {
    File,
    Table,
    Absolute(u32),
}

/// Search options.
#[derive(Debug, Clone)]
pub struct Options {
    pub encodings: Vec<TextEncoding>,
    pub addressing: Vec<Addressing>,
    /// Entry widths in bytes (4 and/or 2).
    pub widths: Vec<usize>,
    pub min_entries: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            // Strictest first: ties between encodings keep the earlier one.
            encodings: vec![
                TextEncoding::Utf8,
                TextEncoding::ShiftJis,
                TextEncoding::Utf16Le,
                TextEncoding::Cp1252,
                TextEncoding::Utf16Be,
            ],
            addressing: vec![Addressing::File, Addressing::Table],
            widths: vec![4, 2],
            min_entries: 4,
        }
    }
}

/// One string a table entry leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub value: u32,
    pub target: usize,
    /// Bytes up to and including the terminator.
    pub len: usize,
    pub text: Message,
}

/// A found table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub offset: usize,
    pub width: usize,
    pub addressing: Addressing,
    pub encoding: TextEncoding,
    pub entries: Vec<Entry>,
}

impl Table {
    pub fn end(&self) -> usize {
        self.offset + self.width * self.entries.len()
    }
    /// Characters in all non-empty strings.
    pub fn chars(&self) -> usize {
        self.entries
            .iter()
            .map(|e| e.text.plain().chars().count())
            .sum()
    }
}

struct Strings<'a> {
    data: &'a [u8],
    enc: TextEncoding,
    cache: HashMap<usize, Option<(usize, usize, bool)>>,
}

impl Strings<'_> {
    /// `(bytes incl. terminator, printable chars, follows a zero unit)` if a string
    /// starts at `o`.
    fn at(&mut self, o: usize) -> Option<(usize, usize, bool)> {
        if let Some(v) = self.cache.get(&o) {
            return *v;
        }
        let v = self.compute(o);
        self.cache.insert(o, v);
        v
    }

    fn compute(&self, o: usize) -> Option<(usize, usize, bool)> {
        let u = self.enc.unit();
        if o >= self.data.len() || !o.is_multiple_of(u) {
            return None;
        }
        let after_zero = o == 0 || self.data[o - u..o].iter().all(|&b| b == 0);
        let mut i = o;
        let mut chars = Vec::new();
        loop {
            if i - o > MAX_STRING {
                return None;
            }
            if unit_at(self.enc, self.data, i)? == 0 {
                break;
            }
            match decode_char(self.enc, self.data, i)? {
                Decoded::Char(c, n) => {
                    chars.push(c);
                    i += n;
                }
                Decoded::Invalid(_) => return None,
            }
        }
        if !chars.is_empty() && !text_like(&chars) {
            return None;
        }
        Some((i + u - o, chars.len(), after_zero))
    }
}

fn read(data: &[u8], p: usize, width: usize) -> Option<u32> {
    Some(match width {
        4 => u32::from_le_bytes(data.get(p..p + 4)?.try_into().ok()?),
        _ => u16::from_le_bytes(data.get(p..p + 2)?.try_into().ok()?) as u32,
    })
}

fn resolve(mode: Addressing, table_start: usize, v: u32) -> Option<usize> {
    match mode {
        Addressing::File => Some(v as usize),
        Addressing::Table => table_start.checked_add(v as usize),
        Addressing::Absolute(base) => v.checked_sub(base).map(|x| x as usize),
    }
}

/// Find string tables in `data`. Overlapping candidates are resolved in favour of the
/// table with the most characters.
pub fn find_tables(data: &[u8], opts: &Options) -> Vec<Table> {
    let mut found: Vec<Table> = Vec::new();
    for &enc in &opts.encodings {
        let mut strings = Strings {
            data,
            enc,
            cache: HashMap::new(),
        };
        for &width in &opts.widths {
            for &mode in &opts.addressing {
                if width == 2 && matches!(mode, Addressing::Absolute(_)) {
                    continue;
                }
                scan(
                    data,
                    &mut strings,
                    width,
                    mode,
                    opts.min_entries,
                    &mut found,
                );
            }
        }
    }
    // Resolve overlaps: keep larger tables first.
    found.sort_by(|a, b| b.chars().cmp(&a.chars()).then(a.offset.cmp(&b.offset)));
    let mut kept: Vec<Table> = Vec::new();
    for t in found {
        if kept
            .iter()
            .all(|k| t.end() <= k.offset || t.offset >= k.end())
        {
            kept.push(t);
        }
    }
    kept.sort_by_key(|t| t.offset);
    kept
}

fn scan(
    data: &[u8],
    strings: &mut Strings<'_>,
    width: usize,
    mode: Addressing,
    min_entries: usize,
    found: &mut Vec<Table>,
) {
    let mut p = 0;
    while p + width <= data.len() {
        let start = p;
        let mut entries: Vec<(u32, usize, usize, usize, bool)> = Vec::new();
        let mut q = p;
        while entries.len() < MAX_ENTRIES {
            let Some(v) = read(data, q, width) else { break };
            let Some(o) = resolve(mode, start, v) else {
                break;
            };
            // Targets inside the table being built are not strings.
            if o >= start && o < q + width {
                break;
            }
            let Some((len, chars, after_zero)) = strings.at(o) else {
                break;
            };
            // A target not after a zero unit must be where the table ends.
            if !after_zero && o < q + width {
                break;
            }
            entries.push((v, o, len, chars, after_zero));
            q += width;
        }
        // Truncate at the first target that is neither after a zero unit nor the end.
        if let Some(k) = entries.iter().position(|e| !e.4 && e.1 != q) {
            entries.truncate(k);
            q = start + k * width;
        }
        let n = entries.len();
        if n >= min_entries {
            let nonempty = entries.iter().filter(|e| e.3 > 0).count();
            let distinct: HashSet<u32> = entries.iter().map(|e| e.0).collect();
            let chars: usize = entries.iter().map(|e| e.3).sum();
            let overlaps = entries.iter().any(|e| e.1 < q && e.1 + e.2 > start);
            if nonempty * 2 >= n
                && nonempty >= min_entries
                && distinct.len() * 2 >= n
                && chars >= 3 * n
                && !overlaps
            {
                let codec = Codec::new(strings.enc, TagStyle::None);
                found.push(Table {
                    offset: start,
                    width,
                    addressing: mode,
                    encoding: strings.enc,
                    entries: entries
                        .iter()
                        .map(|&(value, target, len, _, _)| Entry {
                            value,
                            target,
                            len,
                            text: codec
                                .decode_terminated(data, target)
                                .map(|x| x.0)
                                .unwrap_or_default(),
                        })
                        .collect(),
                });
                p = q;
                continue;
            }
        }
        p += width;
    }
}

/// Every terminated string of at least `min_chars` printable characters, as
/// `(offset, message)` pairs (a "strings" pass that respects the encoding).
pub fn find_strings(data: &[u8], enc: TextEncoding, min_chars: usize) -> Vec<(usize, Message)> {
    let codec = Codec::new(enc, TagStyle::None);
    crate::detect::runs(crate::detect::Candidate::Encoding(enc), data, 0)
        .into_iter()
        .chain(if enc.unit() == 2 {
            crate::detect::runs(crate::detect::Candidate::Encoding(enc), data, 1)
        } else {
            Vec::new()
        })
        .filter(|r| r.chars >= min_chars)
        .map(|r| (r.start, codec.decode_all(&data[r.start..r.end])))
        .collect()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn finds_offset_and_absolute_tables() {
        let words = ["Sword", "Shield", "Potion", "Ether", "Elixir"];
        let mut pool = Vec::new();
        let mut offs = Vec::new();
        let table_len = 4 * words.len() + 8;
        for w in words {
            offs.push((table_len + pool.len()) as u32);
            pool.extend_from_slice(w.as_bytes());
            pool.push(0);
        }
        let mut data = vec![0xEEu8; 8];
        for o in &offs {
            data.extend_from_slice(&o.to_le_bytes());
        }
        data.extend_from_slice(&pool);
        let t = find_tables(&data, &Options::default());
        assert_eq!(t.len(), 1, "{t:?}");
        assert_eq!(t[0].offset, 8);
        assert_eq!(t[0].entries.len(), 5);
        assert_eq!(t[0].entries[4].text.plain(), "Elixir");

        let base = 0x0200_0000u32;
        let mut img = vec![0u8; 8];
        for o in &offs {
            img.extend_from_slice(&(o + base).to_le_bytes());
        }
        img.extend_from_slice(&pool);
        let opts = Options {
            addressing: vec![Addressing::Absolute(base)],
            ..Options::default()
        };
        let t = find_tables(&img, &opts);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].entries[1].text.plain(), "Shield");
    }
}
