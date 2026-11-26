//! JSON export of NITRO-CHARACTER files (everything except pixel data, which goes to
//! PNG).
#[allow(unused_imports)]
use crate::prelude::*;

use serde_json::{json, Value};

use crate::nc::{NcBlock, NcFile};

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn block_json(b: &NcBlock) -> Value {
    match b {
        NcBlock::Char(c) => json!({
            "width": c.width, "height": c.height, "bit_mode": c.bit_mode.to_u32(),
            "characters": c.char_count(),
        }),
        NcBlock::Attr(a) => json!({"width": a.width, "height": a.height, "palettes": a.data}),
        NcBlock::Palt(p) => json!({
            "color_number": p.color_number, "palette_number": p.palette_number,
            "colors": p.colors.iter().map(|c| format!("{c:04x}")).collect::<Vec<_>>(),
        }),
        NcBlock::Scrn(s) => json!({
            "width": s.width, "height": s.height, "rotate_mode": s.rotate_mode,
            "bit_mode": s.bit_mode.to_u32(),
            "entries": if s.eight_bit_names() {
                s.data.iter().map(|&v| v as u32).collect::<Vec<_>>()
            } else {
                s.data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as u32).collect()
            },
        }),
        NcBlock::Clrf(c) => json!({"width": c.width, "height": c.height, "flags": c.flags}),
        NcBlock::Clrc(v) => json!({"clear_code": v}),
        NcBlock::Grid(g) => json!({
            "mode": g.mode, "size_x": g.size_x, "size_y": g.size_y, "ex0": g.ex0, "ex1": g.ex1,
        }),
        NcBlock::Escr(e) => json!({
            "width": e.width, "height": e.height, "clear_code": e.clear_code,
            "reserved": e.reserved,
            "entries": e.entries.iter().map(|x| x.raw).collect::<Vec<_>>(),
        }),
        NcBlock::Cell(c) => json!(c
            .cells
            .iter()
            .map(|objs| objs
                .iter()
                .map(|o| json!({
                    "x": o.x, "y": o.y, "rs_mode": o.rs_mode, "rs_param": o.rs_param,
                    "h_flip": o.h_flip, "v_flip": o.v_flip, "rs_double": o.rs_double,
                    "obj_mode": o.obj_mode, "mosaic": o.mosaic, "color_mode": o.color_mode,
                    "shape": o.shape, "size": o.size, "priority": o.priority,
                    "color_param": o.color_param, "char_name": o.char_name,
                }))
                .collect::<Vec<_>>())
            .collect::<Vec<_>>()),
        NcBlock::Cnum(n) | NcBlock::Grp(n) => json!(n.groups),
        NcBlock::Anim(a) => json!(a
            .animations
            .iter()
            .map(|a| json!({
                "label_index": a.label_index, "comment_index": a.comment_index,
                "frames": a.frames.iter().map(|f| json!({
                    "index": f.index, "wait": f.wait_frames, "rotation": f.rotation,
                    "scale_x": f.scale_x, "scale_y": f.scale_y,
                    "translate_x": f.translate_x, "translate_y": f.translate_y,
                })).collect::<Vec<_>>(),
            }))
            .collect::<Vec<_>>()),
        NcBlock::Actl(a) => json!(a
            .controls
            .iter()
            .map(|c| json!({
                "loop_mode": c.loop_mode.name(), "loop_start_frame": c.loop_start_frame,
                "speed": c.speed,
            }))
            .collect::<Vec<_>>()),
        NcBlock::Mode(m) => json!({"mapping": m.mapping.name(), "compression": m.compression}),
        NcBlock::Char1d(c) => {
            json!({"cell_char_bytes": c.cells.iter().map(Vec::len).collect::<Vec<_>>()})
        }
        NcBlock::Mcel(m) => json!(m
            .multicells
            .iter()
            .map(|n| n
                .iter()
                .map(|n| json!({
                    "x": n.x, "y": n.y, "label_index": n.label_index,
                }))
                .collect::<Vec<_>>())
            .collect::<Vec<_>>()),
        NcBlock::Cctl(c) => json!(c
            .multicells
            .iter()
            .map(|n| n
                .iter()
                .map(|c| json!({
                    "visibility": c.visibility, "play_mode": c.play_mode,
                }))
                .collect::<Vec<_>>())
            .collect::<Vec<_>>()),
        NcBlock::Labl(l) => json!((0..l.labels.len()).map(|i| l.label(i)).collect::<Vec<_>>()),
        NcBlock::Link(t) | NcBlock::Cmnt(t) => json!(lossy(&t.text)),
        NcBlock::Ccmt(c) | NcBlock::Ecmt(c) => {
            json!(c
                .comments
                .iter()
                .map(|c| lossy(c.text()))
                .collect::<Vec<_>>())
        }
        NcBlock::Fcmt(f) => json!(f
            .animations
            .iter()
            .map(|a| a.iter().map(|c| lossy(c.text())).collect::<Vec<_>>())
            .collect::<Vec<_>>()),
        NcBlock::Clbl(c) => json!(c
            .labels
            .iter()
            .map(|l| json!({
                "rgb": l.rgb, "index": l.index,
            }))
            .collect::<Vec<_>>()),
        NcBlock::Extr(b) => {
            json!({"bytes": b.len(), "hex": b.iter().take(64).map(|x| format!("{x:02x}")).collect::<String>()})
        }
    }
}

/// The whole file as JSON: kind, version and each block in stored order.
pub fn nc_to_json(f: &NcFile) -> Value {
    json!({
        "format": lossy(&f.kind.signature()),
        "extension": f.kind.extension(),
        "version": format!("{:#06x}", f.frame.version),
        "blocks": f.blocks.iter().map(|b| json!({
            "kind": lossy(&b.kind()),
            "data": block_json(b),
        })).collect::<Vec<_>>(),
    })
}
