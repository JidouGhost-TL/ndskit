//! JSON and PO export / import for message resources.
//!
//! Messages are carried in the lossless escaped form ([`Message::to_escaped`]). Import
//! compares each text with the current message: when nothing changed the resource is
//! left untouched (so an unedited round trip is byte-identical, shared offsets and slack
//! included); when anything changed DAT1 is rebuilt in the converter layout
//! ([`Bmg::set_messages`]). STR1 strings can be edited the same way; STR1 is then rebuilt
//! (leading zero unit, strings in pool order, padding to 32) and the INF1 attribute
//! columns detected as STR1 references ([`Bmg::string_ref_columns`]) are remapped.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::bmg::{Block, Bmg, FlowNode, BLOCK_ALIGN};
use crate::message::{Codec, Message, Segment, TagStyle};
use formatkit_core::{Error, Result};
use serde_json::{json, Value};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn tag_list(m: &Message) -> Vec<Value> {
    m.segments
        .iter()
        .filter_map(|s| match s {
            Segment::Tag(t) => Some(json!({
                "group": t.group, "number": t.number, "params": hex(&t.params),
                "name": t.system_name(),
            })),
            _ => None,
        })
        .collect()
}

/// JSON view of a message resource.
pub fn bmg_to_json(b: &Bmg) -> Result<Value> {
    let msgs = b.messages()?;
    let info = b.info().ok_or(Error::Malformed("no INF1".into()))?;
    let ids = b.ids();
    let codec = b.codec()?;
    let messages: Vec<Value> = msgs
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let e = &info.entries[i];
            let mut v = json!({
                "index": i,
                "offset": e.offset,
                "text": m.to_escaped(),
                "plain": m.plain(),
            });
            if !e.attributes.is_empty() {
                v["attributes"] = json!(hex(&e.attributes));
            }
            if let Some(id) = ids.and_then(|d| d.ids.get(i)) {
                v["id"] = json!(id);
            }
            let tags = tag_list(m);
            if !tags.is_empty() {
                v["tags"] = json!(tags);
            }
            v
        })
        .collect();
    let strings: Vec<Value> = b
        .string_pool()?
        .iter()
        .map(|(o, m)| json!({"offset": o, "text": m.to_escaped()}))
        .collect();
    let blocks: Vec<Value> = b
        .blocks
        .iter()
        .map(|bl| json!(String::from_utf8_lossy(&bl.kind())))
        .collect();
    let mut out = json!({
        "format": "MESGbmg1",
        "big_endian": b.big_endian,
        "charset": b.charset.name(),
        "charset_raw": b.charset.to_raw(),
        "encoding": codec.encoding.name(),
        "declared_size": b.declared_size,
        "blocks": blocks,
        "group_id": info.group_id,
        "default_color": info.default_color,
        "message_id_exp": info.message_id_exp,
        "entry_size": info.entry_size,
        "messages": messages,
    });
    if !strings.is_empty() {
        out["strings"] = json!(strings);
        out["string_ref_columns"] = json!(b.string_ref_columns());
    }
    if let Some(m) = ids {
        out["mid1"] = json!({"format": m.format, "info": m.info});
    }
    if let Some(f) = b.flow() {
        let nodes: Vec<Value> = f
            .nodes
            .iter()
            .map(|n| match n {
                FlowNode::Message {
                    group,
                    message_index,
                    next_node,
                    next_group,
                    ..
                } => json!({"type": "message", "group": group, "message": message_index,
                    "next_node": next_node, "next_group": next_group}),
                FlowNode::Branch {
                    num_branch,
                    node_data,
                    user_param,
                    branch_info_index,
                } => json!({"type": "branch", "branches": num_branch, "node_data": node_data,
                    "user_param": user_param, "branch_info_index": branch_info_index}),
                FlowNode::Other(r) => json!({"type": r[0], "raw": hex(r)}),
            })
            .collect();
        out["flow"] = json!({"nodes": nodes, "branch_index": f.branch_index,
            "branch_group": f.branch_group});
    }
    Ok(out)
}

/// Apply edited texts. `edits` maps message index → escaped text; `str_edits` maps STR1
/// offset → escaped text.
pub fn apply_edits(
    b: &mut Bmg,
    edits: &HashMap<usize, String>,
    str_edits: &HashMap<u32, String>,
) -> Result<()> {
    let mut msgs = b.messages()?;
    let mut changed = false;
    for (&i, t) in edits {
        let m = Message::from_escaped(t)?;
        let slot = msgs.get_mut(i).ok_or(Error::InvalidField {
            what: "message index",
            value: i as u64,
        })?;
        if *slot != m {
            *slot = m;
            changed = true;
        }
    }
    if changed {
        b.set_messages(&msgs)?;
    }
    if !str_edits.is_empty() {
        let pool = b.string_pool()?;
        let mut any = false;
        let mut new: Vec<(u32, Message)> = Vec::with_capacity(pool.len());
        for (o, m) in pool {
            match str_edits.get(&o) {
                Some(t) => {
                    let nm = Message::from_escaped(t)?;
                    any |= nm != m;
                    new.push((o, nm));
                }
                None => new.push((o, m)),
            }
        }
        if any {
            rebuild_strings(b, &new)?;
        }
    }
    Ok(())
}

fn rebuild_strings(b: &mut Bmg, strings: &[(u32, Message)]) -> Result<()> {
    let cols = b.string_ref_columns();
    let codec = Codec::new(b.codec()?.encoding, TagStyle::None);
    let u = codec.encoding.unit();
    let mut pool = vec![0u8; u];
    let mut map = HashMap::new();
    map.insert(0u32, 0u32);
    for (o, m) in strings {
        map.insert(*o, pool.len() as u32);
        pool.extend(codec.encode_terminated(m)?);
    }
    while !(pool.len() + 8).is_multiple_of(BLOCK_ALIGN) {
        pool.push(0);
    }
    let be = b.big_endian;
    let old_len = b.to_bytes()?.len();
    for bl in b.blocks.iter_mut() {
        match bl {
            Block::Strings(s) => *s = pool.clone(),
            Block::Info(info) => {
                for e in info.entries.iter_mut() {
                    for &c in &cols {
                        let a = &mut e.attributes[c..c + 4];
                        let v = if be {
                            u32::from_be_bytes([a[0], a[1], a[2], a[3]])
                        } else {
                            u32::from_le_bytes([a[0], a[1], a[2], a[3]])
                        };
                        let nv = *map.get(&v).ok_or(Error::Malformed(format!(
                            "STR1 reference {v:#x} is not a string start"
                        )))?;
                        a.copy_from_slice(&if be {
                            nv.to_be_bytes()
                        } else {
                            nv.to_le_bytes()
                        });
                    }
                }
            }
            _ => {}
        }
    }
    let new_len = b.to_bytes()?.len();
    b.declared_size = (b.declared_size as i64 + new_len as i64 - old_len as i64) as u32;
    Ok(())
}

/// Apply a JSON export (possibly edited) back onto the resource it came from.
pub fn apply_json(b: &mut Bmg, v: &Value) -> Result<()> {
    let mut edits = HashMap::new();
    for m in v["messages"].as_array().into_iter().flatten() {
        let i = m["index"]
            .as_u64()
            .ok_or(Error::Malformed("message without index".into()))?;
        let t = m["text"]
            .as_str()
            .ok_or(Error::Malformed("message without text".into()))?;
        edits.insert(i as usize, t.to_string());
    }
    let mut str_edits = HashMap::new();
    for s in v["strings"].as_array().into_iter().flatten() {
        let o = s["offset"]
            .as_u64()
            .ok_or(Error::Malformed("string without offset".into()))?;
        let t = s["text"]
            .as_str()
            .ok_or(Error::Malformed("string without text".into()))?;
        str_edits.insert(o as u32, t.to_string());
    }
    apply_edits(b, &edits, &str_edits)
}

fn po_quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            '\r' => o.push_str("\\r"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\x{:02x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn po_unquote(s: &str) -> Result<String> {
    let s = s.trim();
    let inner = s
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .ok_or_else(|| Error::Malformed(format!("bad PO string {s:?}")))?;
    let mut o = String::new();
    let mut it = inner.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('\\') => o.push('\\'),
            Some('"') => o.push('"'),
            Some('n') => o.push('\n'),
            Some('t') => o.push('\t'),
            Some('r') => o.push('\r'),
            Some('x') => {
                let h: String = it.by_ref().take(2).collect();
                let v = u32::from_str_radix(&h, 16)
                    .map_err(|_| Error::Malformed(format!("bad PO escape \\x{h}")))?;
                o.push(char::from_u32(v).unwrap_or('\0'));
            }
            other => return Err(Error::Malformed(format!("bad PO escape {other:?}"))),
        }
    }
    Ok(o)
}

/// PO template: one entry per non-empty message (`msgctxt "<name>#<index>"`, with the
/// MID1 ID as a comment when present) and per STR1 string (`msgctxt
/// "<name>#str@<offset>"`). `msgid` is the escaped original, `msgstr` is empty.
pub fn bmg_to_po(b: &Bmg, name: &str) -> Result<String> {
    let mut o =
        String::from("msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\n");
    let ids = b.ids();
    for (i, m) in b.messages()?.iter().enumerate() {
        let t = m.to_escaped();
        if t.is_empty() {
            continue;
        }
        if let Some(id) = ids.and_then(|d| d.ids.get(i)) {
            o.push_str(&format!("#. id {id}\n"));
        }
        o.push_str(&format!(
            "msgctxt {}\nmsgid {}\nmsgstr \"\"\n\n",
            po_quote(&format!("{name}#{i}")),
            po_quote(&t)
        ));
    }
    for (off, m) in b.string_pool()? {
        let t = m.to_escaped();
        if t.is_empty() {
            continue;
        }
        o.push_str(&format!(
            "msgctxt {}\nmsgid {}\nmsgstr \"\"\n\n",
            po_quote(&format!("{name}#str@{off}")),
            po_quote(&t)
        ));
    }
    Ok(o)
}

/// Apply a PO file: every entry with a non-empty `msgstr` replaces its message / string.
pub fn apply_po(b: &mut Bmg, po: &str) -> Result<()> {
    let mut edits = HashMap::new();
    let mut str_edits = HashMap::new();
    let mut ctx: Option<String> = None;
    let mut msgstr: Option<String> = None;
    let mut cur = "";
    let mut flush = |ctx: &mut Option<String>, msgstr: &mut Option<String>| -> Result<()> {
        if let (Some(c), Some(s)) = (ctx.take(), msgstr.take()) {
            if !s.is_empty() {
                let key = c.rsplit_once('#').map(|x| x.1).unwrap_or("");
                if let Some(off) = key.strip_prefix("str@") {
                    let off: u32 = off
                        .parse()
                        .map_err(|_| Error::Malformed(format!("bad msgctxt {c}")))?;
                    str_edits.insert(off, s);
                } else {
                    let i: usize = key
                        .parse()
                        .map_err(|_| Error::Malformed(format!("bad msgctxt {c}")))?;
                    edits.insert(i, s);
                }
            }
        }
        Ok(())
    };
    for line in po.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some(r) = l.strip_prefix("msgctxt ") {
            flush(&mut ctx, &mut msgstr)?;
            ctx = Some(po_unquote(r)?);
            cur = "ctx";
        } else if l.starts_with("msgid ") {
            cur = "id";
        } else if let Some(r) = l.strip_prefix("msgstr ") {
            msgstr = Some(po_unquote(r)?);
            cur = "str";
        } else if l.starts_with('"') {
            let v = po_unquote(l)?;
            match cur {
                "str" => msgstr.get_or_insert_with(String::new).push_str(&v),
                "ctx" => ctx.get_or_insert_with(String::new).push_str(&v),
                _ => {}
            }
        }
    }
    flush(&mut ctx, &mut msgstr)?;
    apply_edits(b, &edits, &str_edits)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn po_quoting() {
        let s = "a\\[b\"c\nd\u{1}";
        assert_eq!(po_unquote(&po_quote(s)).unwrap(), s);
    }
}
