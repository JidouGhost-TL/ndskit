//! Neutral JSON export of every model, with decoded field meanings alongside the stored
//! values. The export is descriptive; byte-exact round-trips go through the binary
//! writer.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::anim::{AnimBank, FrameContent};
use crate::cell::CellBank;
use crate::entity::{EntityBank, EntityType};
use crate::file::{FileBlock, G2dFile};
use crate::label::LabelBlock;
use crate::multicell::MultiCellBank;
use crate::oam::{OamAttr, ObjEffect, ObjMode};
use crate::userex::UserExBlock;
use serde_json::{json, Value};

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn labels(l: Option<&LabelBlock>) -> Value {
    match l {
        Some(LabelBlock::Names { names, .. }) => names
            .iter()
            .map(|n| Value::String(String::from_utf8_lossy(n).into()))
            .collect(),
        Some(LabelBlock::Raw(b)) => json!({ "raw": hex(b) }),
        None => Value::Null,
    }
}

fn file_json<B: crate::Bank>(f: &G2dFile<B>, bank: Value) -> Value {
    let blocks: Vec<Value> = f
        .blocks
        .iter()
        .map(|b| match b {
            FileBlock::Bank => json!("bank"),
            FileBlock::Labels(_) => json!("LABL"),
            FileBlock::UserExt(p) => json!({ "UEXT": hex(p) }),
            FileBlock::Other { kind, payload } => {
                json!({ String::from_utf8_lossy(kind).to_string(): hex(payload) })
            }
        })
        .collect();
    json!({
        "signature": String::from_utf8_lossy(&f.signature),
        "version": format!("{}.{}", f.version >> 8, f.version & 0xFF),
        "blocks": blocks,
        "labels": labels(f.labels()),
        "bank": bank,
    })
}

fn userex(e: &Option<(u32, UserExBlock)>) -> Value {
    match e {
        None => Value::Null,
        Some((_, UserExBlock::CellAttr { bank, .. })) => json!({
            "kind": "UCAT",
            "num_attribute": bank.num_attribute,
            "values": bank.cells.iter().map(|(_, v)| json!(v)).collect::<Vec<_>>(),
        }),
        Some((_, UserExBlock::AnimAttr { bank, .. })) => json!({
            "kind": "UAAT",
            "num_attribute": bank.num_attribute,
            "sequences": bank.sequences.iter().map(|s| json!({
                "values": s.values,
                "frames": s.frames.iter().map(|f| json!(f.values)).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        }),
        Some((_, UserExBlock::Other { id, body, .. })) => json!({
            "kind": String::from_utf8_lossy(id),
            "body": hex(body),
        }),
    }
}

/// One OBJ, decoded.
pub fn oam_json(o: &OamAttr) -> Value {
    let (w, h) = o.dimensions().unwrap_or((0, 0));
    let effect = match o.effect() {
        ObjEffect::Normal { flip_h, flip_v } => {
            json!({"kind": "normal", "flip_h": flip_h, "flip_v": flip_v})
        }
        ObjEffect::Affine { param, double } => {
            json!({"kind": "affine", "param": param, "double_size": double})
        }
        ObjEffect::Hidden => json!({"kind": "hidden"}),
    };
    let mode = match o.mode() {
        ObjMode::Normal => "normal",
        ObjMode::Translucent => "translucent",
        ObjMode::ObjWindow => "obj_window",
        ObjMode::Bitmap => "bitmap",
    };
    json!({
        "attr": [o.attr0, o.attr1, o.attr2],
        "x": o.x(), "y": o.y(), "width": w, "height": h,
        "effect": effect, "mode": mode, "mosaic": o.mosaic(),
        "bpp": if o.is_8bpp() { 8 } else { 4 },
        "char_name": o.char_name(), "priority": o.priority(), "palette": o.palette(),
    })
}

pub fn cell_bank_json(b: &CellBank) -> Value {
    let cells: Vec<Value> = b
        .cells
        .iter()
        .map(|c| {
            json!({
                "cell_attr": c.cell_attr,
                "flip": {"h": c.flip_h(), "v": c.flip_v(), "hv": c.flip_hv()},
                "bounding_radius": c.bounding_radius(),
                "bounds": c.bounds.map(|r| json!({
                    "min_x": r.min_x, "min_y": r.min_y, "max_x": r.max_x, "max_y": r.max_y,
                })),
                "oams": c.oams.iter().map(oam_json).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "mapping": b.mapping.name(),
        "has_bounding_rects": b.has_bounding_rects(),
        "cells": cells,
        "vram_transfer": b.vram_transfer.as_ref().map(|v| json!({
            "max_bytes": v.max_bytes,
            "cells": v.cells.iter().map(|t| json!({"src_offset": t.src_offset, "size": t.size})).collect::<Vec<_>>(),
        })),
        "extended": userex(&b.extended),
    })
}

fn content_json(c: &FrameContent) -> Value {
    match *c {
        FrameContent::Index(i) => json!({"index": i}),
        FrameContent::Srt(s) => json!({
            "index": s.index,
            "rot_z": s.rot_z,
            "rot_deg": s.rot_z as f64 * 360.0 / 65536.0,
            "sx": s.sx as f64 / 4096.0,
            "sy": s.sy as f64 / 4096.0,
            "px": s.px, "py": s.py,
        }),
        FrameContent::T { index, px, py, .. } => json!({"index": index, "px": px, "py": py}),
    }
}

pub fn anim_bank_json(b: &AnimBank) -> Value {
    json!({
        "num_total_frames": b.num_total_frames,
        "sequences": b.sequences.iter().map(|s| json!({
            "type": match s.anim_type { crate::AnimType::Cell => "cell", crate::AnimType::MultiCell => "multicell" },
            "element": s.element.name(),
            "play_mode": s.play_mode.name(),
            "loop_start": s.loop_start,
            "total_video_frames": s.total_video_frames(),
            "frames": s.frames.iter().map(|f| json!({
                "duration": f.frames,
                "content": content_json(&f.content),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "extended": userex(&b.extended),
    })
}

pub fn multicell_bank_json(b: &MultiCellBank) -> Value {
    json!({
        "multicells": b.multicells.iter().map(|m| json!({
            "num_cell_anim": m.num_cell_anim,
            "nodes": m.nodes.iter().map(|n| json!({
                "anim_sequence": n.anim_sequence_idx,
                "x": n.x, "y": n.y,
                "play_mode": n.play_mode().name(),
                "visible": n.visible(),
                "cell_anim_idx": n.cell_anim_idx(),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "extended": userex(&b.extended),
    })
}

pub fn entity_bank_json(b: &EntityBank) -> Value {
    json!({
        "entities": b.entities.iter().map(|e| json!({
            "type": match e.entity_type { EntityType::Cell => "cell", EntityType::MultiCell => "multicell" },
            "sequences": e.sequences,
        })).collect::<Vec<_>>(),
        "extended": userex(&b.extended),
    })
}

pub fn ncer_json(f: &crate::Ncer) -> Value {
    file_json(f, cell_bank_json(&f.bank))
}
pub fn nanr_json(f: &crate::Nanr) -> Value {
    file_json(f, anim_bank_json(&f.bank))
}
pub fn nmcr_json(f: &crate::Nmcr) -> Value {
    file_json(f, multicell_bank_json(&f.bank))
}
pub fn nenr_json(f: &crate::Nenr) -> Value {
    file_json(f, entity_bank_json(&f.bank))
}
