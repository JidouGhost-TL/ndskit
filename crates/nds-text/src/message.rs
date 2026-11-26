//! Messages as sequences of text, control tags and raw bytes, and their lossless escaped
//! text form.
//!
//! # Binary tags (MessageEditor)
//! `TagType.h` defines `TAG_MARK 0x1A` ("binary tag start code"), a tag ID made of a
//! `TagGroup` (u8) and a `TagNumber` (u16), and at most `TAG_PARAM_MAX` (8) parameters of
//! types string / 1 / 2 / 4 bytes / message ID, with a binary tag at most
//! `TAG_BINARY_MAX` (256) bytes. `SystemTagDefine.h` names the system groups (0xC0-0xFF,
//! 0xFF = system) and the system tag numbers in group 0xFF (colour 0, size 1, ruby 2,
//! font 3, word 4, message 5, jump 6, extended ruby 7).
//!
//! The byte layout of a tag after the mark is corpus-derived (consistent across all
//! 9,004 unique message resources of 15 titles):
//! - single-byte charsets (one-byte, Shift_JIS, UTF-8): `1A size group number:u16 params`
//!   with `size` the whole tag length including the mark (minimum 5);
//! - UTF-16: `001A:u16 size:u8 group:u8 number:u16 params`, `size` again the whole tag
//!   length (minimum 6, always even in the corpus).
//!
//! # Escaped form
//! Text is written as-is except `\` → `\\` and `[` → `\[`. A tag is
//! `[GG:NNNN]` or `[GG:NNNN:hex-params]` (group and number in hex, parameters as raw
//! hex bytes), following MessageEditor's own source view (`[FF:00:...]`,
//! `TT_OPEN_CHAR '['`, `TT_PUNCT_CHAR ':'`, `TT_CLOSE_CHAR ']'`, `TT_SOURCE_ESCAPE '\'`).
//! Bytes that are not a losslessly decodable character are `[raw:hex]`. The form parses
//! back to the identical segment list, so binary → text → binary is byte-identical.
#[allow(unused_imports)]
use crate::prelude::*;
use crate::encoding::{decode_char, encode_char, push_unit, unit_at, Decoded, TextEncoding};
use formatkit_core::{Error, Result};

/// MessageEditor binary tag start code (`TAG_MARK`).
pub const TAG_MARK: u16 = 0x1A;
/// Largest binary tag (`TAG_BINARY_MAX`).
pub const TAG_BINARY_MAX: usize = 256;
/// System tag group (`TAGGROUP_SYSTEM`).
pub const TAGGROUP_SYSTEM: u8 = 0xFF;

/// A control tag.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Tag {
    pub group: u8,
    pub number: u16,
    /// Parameter bytes exactly as stored (any alignment padding included).
    pub params: Vec<u8>,
}

impl Tag {
    /// Name of a system tag (group 0xFF), from `SystemTagDefine.h`.
    pub fn system_name(&self) -> Option<&'static str> {
        if self.group != TAGGROUP_SYSTEM {
            return None;
        }
        Some(match self.number {
            0 => "color",
            1 => "size",
            2 => "ruby",
            3 => "font",
            4 => "word",
            5 => "message",
            6 => "jump",
            7 => "ruby_ex",
            _ => return None,
        })
    }
}

/// One piece of a message.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Segment {
    Text(String),
    Tag(Tag),
    /// Bytes kept verbatim (undecodable in the message's encoding, or a malformed tag).
    Raw(Vec<u8>),
}

/// A decoded message.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Message {
    pub segments: Vec<Segment>,
}

/// How tags are framed inside strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagStyle {
    /// No tags: every unit is text.
    None,
    /// MessageEditor binary tags (see module docs).
    MessageEditor,
}

/// Decoding parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Codec {
    pub encoding: TextEncoding,
    pub tags: TagStyle,
    /// Byte order of multi-byte tag fields (tag number).
    pub big_endian: bool,
}

impl Codec {
    pub fn new(encoding: TextEncoding, tags: TagStyle) -> Self {
        Codec {
            encoding,
            tags,
            big_endian: encoding == TextEncoding::Utf16Be,
        }
    }

    fn tag_header(&self) -> usize {
        if self.encoding.unit() == 2 {
            6
        } else {
            5
        }
    }

    /// Try to read a tag at `pos`. Returns the tag and its length.
    fn read_tag(&self, b: &[u8], pos: usize) -> Option<(Tag, usize)> {
        if self.tags != TagStyle::MessageEditor || unit_at(self.encoding, b, pos)? != TAG_MARK {
            return None;
        }
        let u = self.encoding.unit();
        let size = *b.get(pos + u)? as usize;
        if size < self.tag_header() || pos + size > b.len() {
            return None;
        }
        let group = b[pos + u + 1];
        let nb = [b[pos + u + 2], b[pos + u + 3]];
        let number = if self.big_endian {
            u16::from_be_bytes(nb)
        } else {
            u16::from_le_bytes(nb)
        };
        let params = b[pos + self.tag_header()..pos + size].to_vec();
        Some((
            Tag {
                group,
                number,
                params,
            },
            size,
        ))
    }

    fn write_tag(&self, t: &Tag, out: &mut Vec<u8>) -> Result<()> {
        let size = self.tag_header() + t.params.len();
        if size > 255 {
            return Err(Error::InvalidField {
                what: "tag size",
                value: size as u64,
            });
        }
        push_unit(self.encoding, TAG_MARK, out);
        out.push(size as u8);
        out.push(t.group);
        if self.big_endian {
            out.extend_from_slice(&t.number.to_be_bytes());
        } else {
            out.extend_from_slice(&t.number.to_le_bytes());
        }
        out.extend_from_slice(&t.params);
        Ok(())
    }

    /// Decode a zero-terminated message starting at `pos`. Returns the message and the
    /// number of bytes consumed including the terminator. Errors if no terminator.
    pub fn decode_terminated(&self, b: &[u8], pos: usize) -> Result<(Message, usize)> {
        let mut segs = Vec::new();
        let mut i = pos;
        loop {
            match unit_at(self.encoding, b, i) {
                None => return Err(Error::Malformed(format!("unterminated string at {pos:#x}"))),
                Some(0) => {
                    i += self.encoding.unit();
                    break;
                }
                Some(_) => {}
            }
            i += self.step(b, i, &mut segs);
        }
        Ok((Message { segments: segs }, i - pos))
    }

    /// Decode all of `b` as one message (no terminator expected; zero units are text).
    pub fn decode_all(&self, b: &[u8]) -> Message {
        let mut segs = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b.len() - i < self.encoding.unit() {
                push_raw(&mut segs, &b[i..]);
                break;
            }
            i += self.step(b, i, &mut segs);
        }
        Message { segments: segs }
    }

    fn step(&self, b: &[u8], i: usize, segs: &mut Vec<Segment>) -> usize {
        if let Some((tag, n)) = self.read_tag(b, i) {
            segs.push(Segment::Tag(tag));
            return n;
        }
        match decode_char(self.encoding, b, i) {
            Some(Decoded::Char(c, n)) => {
                match segs.last_mut() {
                    Some(Segment::Text(s)) => s.push(c),
                    _ => segs.push(Segment::Text(c.to_string())),
                }
                n
            }
            Some(Decoded::Invalid(n)) => {
                push_raw(segs, &b[i..i + n]);
                n
            }
            None => {
                push_raw(segs, &b[i..]);
                b.len() - i
            }
        }
    }

    /// Encode a message (without terminator).
    pub fn encode(&self, m: &Message) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        for s in &m.segments {
            match s {
                Segment::Text(t) => {
                    for c in t.chars() {
                        if !encode_char(self.encoding, c, &mut out) {
                            return Err(Error::InvalidField {
                                what: "character not representable in the encoding",
                                value: c as u64,
                            });
                        }
                    }
                }
                Segment::Tag(t) => self.write_tag(t, &mut out)?,
                Segment::Raw(r) => out.extend_from_slice(r),
            }
        }
        Ok(out)
    }

    /// Encode a message followed by a zero unit.
    pub fn encode_terminated(&self, m: &Message) -> Result<Vec<u8>> {
        let mut out = self.encode(m)?;
        push_unit(self.encoding, 0, &mut out);
        Ok(out)
    }
}

fn push_raw(segs: &mut Vec<Segment>, bytes: &[u8]) {
    match segs.last_mut() {
        Some(Segment::Raw(r)) => r.extend_from_slice(bytes),
        _ => segs.push(Segment::Raw(bytes.to_vec())),
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect()
}

fn unhex(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return Err(Error::Malformed(format!("odd hex length in {s:?}")));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&s[i..i + 2], 16)
                .map_err(|_| Error::Malformed(format!("bad hex {s:?}")))
        })
        .collect()
}

impl Message {
    /// Plain text of the message, tags and raw bytes dropped.
    pub fn plain(&self) -> String {
        self.segments
            .iter()
            .filter_map(|s| match s {
                Segment::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    }

    /// Lossless escaped form (see module docs).
    pub fn to_escaped(&self) -> String {
        let mut out = String::new();
        for s in &self.segments {
            match s {
                Segment::Text(t) => {
                    for c in t.chars() {
                        match c {
                            '\\' => out.push_str("\\\\"),
                            '[' => out.push_str("\\["),
                            _ => out.push(c),
                        }
                    }
                }
                Segment::Tag(t) => {
                    out.push_str(&format!("[{:02X}:{:04X}", t.group, t.number));
                    if !t.params.is_empty() {
                        out.push(':');
                        out.push_str(&hex(&t.params));
                    }
                    out.push(']');
                }
                Segment::Raw(r) => out.push_str(&format!("[raw:{}]", hex(r))),
            }
        }
        out
    }

    /// Parse the escaped form.
    pub fn from_escaped(s: &str) -> Result<Message> {
        let mut segs: Vec<Segment> = Vec::new();
        let mut it = s.char_indices().peekable();
        let push_char = |segs: &mut Vec<Segment>, c: char| match segs.last_mut() {
            Some(Segment::Text(t)) => t.push(c),
            _ => segs.push(Segment::Text(c.to_string())),
        };
        while let Some((i, c)) = it.next() {
            match c {
                '\\' => match it.next() {
                    Some((_, e @ ('\\' | '['))) => push_char(&mut segs, e),
                    other => {
                        return Err(Error::Malformed(format!(
                            "bad escape at {i}: {:?}",
                            other.map(|x| x.1)
                        )))
                    }
                },
                '[' => {
                    let end = s[i..]
                        .find(']')
                        .ok_or_else(|| Error::Malformed(format!("unclosed tag at {i}")))?;
                    let body = &s[i + 1..i + end];
                    while it.peek().is_some_and(|&(j, _)| j <= i + end) {
                        it.next();
                    }
                    if let Some(h) = body.strip_prefix("raw:") {
                        let bytes = unhex(h)?;
                        push_raw(&mut segs, &bytes);
                        continue;
                    }
                    let mut parts = body.splitn(3, ':');
                    let g = parts.next().unwrap_or("");
                    let n = parts
                        .next()
                        .ok_or_else(|| Error::Malformed(format!("bad tag [{body}]")))?;
                    let group = u8::from_str_radix(g, 16)
                        .map_err(|_| Error::Malformed(format!("bad tag group [{body}]")))?;
                    let number = u16::from_str_radix(n, 16)
                        .map_err(|_| Error::Malformed(format!("bad tag number [{body}]")))?;
                    let params = match parts.next() {
                        Some(p) => unhex(p)?,
                        None => Vec::new(),
                    };
                    segs.push(Segment::Tag(Tag {
                        group,
                        number,
                        params,
                    }));
                }
                _ => push_char(&mut segs, c),
            }
        }
        Ok(Message { segments: segs })
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn tags_single_and_double_byte() {
        let c = Codec::new(TextEncoding::Utf8, TagStyle::MessageEditor);
        let b = b"\x1a\x06\xff\x00\x00\x01Hi[\\\x00";
        let (m, n) = c.decode_terminated(b, 0).unwrap();
        assert_eq!(n, b.len());
        assert_eq!(m.to_escaped(), "[FF:0000:01]Hi\\[\\\\");
        let back = Message::from_escaped(&m.to_escaped()).unwrap();
        assert_eq!(back, m);
        assert_eq!(c.encode_terminated(&back).unwrap(), b);

        let c = Codec::new(TextEncoding::Utf16Le, TagStyle::MessageEditor);
        let b = [0x1a, 0, 8, 0xff, 0, 0, 1, 0, b'A', 0, 0, 0];
        let (m, n) = c.decode_terminated(&b, 0).unwrap();
        assert_eq!(n, 12);
        assert_eq!(m.to_escaped(), "[FF:0000:0100]A");
        assert_eq!(c.encode_terminated(&m).unwrap(), b);
    }

    #[test]
    fn raw_bytes_survive() {
        let c = Codec::new(TextEncoding::ShiftJis, TagStyle::MessageEditor);
        let b = [0x82, 0xA0, 0xFF, 0x81, 0x1A, 0x02, 0x41, 0];
        let (m, _) = c.decode_terminated(&b, 0).unwrap();
        let e = m.to_escaped();
        let back = Message::from_escaped(&e).unwrap();
        assert_eq!(c.encode_terminated(&back).unwrap(), b, "{e}");
    }
}
