//! Geometry-engine display lists: packed command words and their parameters.
//!
//! Source: NITRO Programming Manual §6.2.6 "Geometry Commands" (command packing, figures
//! 6-8 to 6-12), table 6-3 (command codes and parameter word counts), and the per-command
//! register layouts (§6.2.x: VTX_16, VTX_10, VTX_XY/XZ/YZ, VTX_DIFF, NORMAL, TEXCOORD,
//! COLOR, BEGIN_VTXS, MTX_RESTORE, ...).
//!
//! A display list is a sequence of packets: one word holding up to four command codes
//! (lowest byte first, unused bytes 0), then the parameter words of those commands in
//! order. When the highest valid command of a packet takes no parameters, one zero word
//! follows (figure 6-12); that word is kept as [`Packet::pad`].
#[allow(unused_imports)]
use crate::prelude::*;
use crate::{Error, Reader, Result};

/// Number of parameter words of a geometry command code, or `None` when undefined.
pub fn param_words(code: u8) -> Option<usize> {
    Some(match code {
        0x00 => 0,
        0x10 => 1,
        0x11 => 0,
        0x12..=0x14 => 1,
        0x15 => 0,
        0x16 => 16,
        0x17 => 12,
        0x18 => 16,
        0x19 => 12,
        0x1a => 9,
        0x1b | 0x1c => 3,
        0x20..=0x22 => 1,
        0x23 => 2,
        0x24..=0x2b => 1,
        0x30..=0x33 => 1,
        0x34 => 32,
        0x40 => 1,
        0x41 => 0,
        0x50 | 0x60 => 1,
        0x70 => 3,
        0x71 => 2,
        0x72 => 1,
        _ => return None,
    })
}

/// One packet: four command codes and the parameter words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub codes: [u8; 4],
    pub params: Vec<u32>,
    /// The trailing zero word after a packet whose last valid command has no parameters.
    pub pad: bool,
}

/// A display list as packets.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DisplayList {
    pub packets: Vec<Packet>,
}

/// Sign-extend the low `bits` bits of `v`.
pub fn sext(v: u32, bits: u32) -> i32 {
    let s = 32 - bits;
    ((v << s) as i32) >> s
}

/// Primitive type of `Begin` (BEGIN_VTXS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Primitive {
    Triangles,
    Quads,
    TriangleStrip,
    QuadStrip,
}

/// A decoded geometry command.
#[derive(Debug, Clone, PartialEq)]
pub enum GeCmd {
    Nop,
    MatrixMode(u32),
    PushMatrix,
    PopMatrix(i32),
    StoreMatrix(u32),
    RestoreMatrix(u32),
    Identity,
    LoadMatrix44([i32; 16]),
    LoadMatrix43([i32; 12]),
    MultMatrix44([i32; 16]),
    MultMatrix43([i32; 12]),
    MultMatrix33([i32; 9]),
    Scale([i32; 3]),
    Translate([i32; 3]),
    /// Vertex color, BGR555.
    Color(u16),
    /// Normal, s.9 fixed point per component.
    Normal([i16; 3]),
    /// Texture coordinates, s11.4 texels.
    TexCoord([i16; 2]),
    /// VTX_16: s3.12.
    Vertex16([i16; 3]),
    /// VTX_10: s3.6 (scaled to s3.12 by `<< 6`).
    Vertex10([i16; 3]),
    VertexXY([i16; 2]),
    VertexXZ([i16; 2]),
    VertexYZ([i16; 2]),
    /// VTX_DIFF: 10-bit signed deltas, sign-extended to 16 bits and added to the last
    /// vertex's s3.12 coordinates (figure 6-22).
    VertexDiff([i16; 3]),
    PolygonAttr(u32),
    TexImageParam(u32),
    TexPlttBase(u32),
    MaterialColor0(u32),
    MaterialColor1(u32),
    LightVector(u32),
    LightColor(u32),
    Shininess(Vec<u32>),
    Begin(Primitive),
    End,
    SwapBuffers(u32),
    Viewport(u32),
    BoxTest([u32; 3]),
    PositionTest([u32; 2]),
    VectorTest(u32),
}

fn arr<const N: usize>(p: &[u32]) -> [i32; N] {
    let mut a = [0i32; N];
    for (d, s) in a.iter_mut().zip(p) {
        *d = *s as i32;
    }
    a
}

/// Decode one command from its code and parameters.
pub fn decode_cmd(code: u8, p: &[u32]) -> GeCmd {
    let w = p.first().copied().unwrap_or(0);
    let lo = |v: u32| v as u16 as i16;
    let hi = |v: u32| (v >> 16) as u16 as i16;
    let t10 = |v: u32, s: u32| sext(v >> s, 10) as i16;
    match code {
        0x10 => GeCmd::MatrixMode(w & 3),
        0x11 => GeCmd::PushMatrix,
        0x12 => GeCmd::PopMatrix(sext(w, 6)),
        0x13 => GeCmd::StoreMatrix(w & 0x1f),
        0x14 => GeCmd::RestoreMatrix(w & 0x1f),
        0x15 => GeCmd::Identity,
        0x16 => GeCmd::LoadMatrix44(arr(p)),
        0x17 => GeCmd::LoadMatrix43(arr(p)),
        0x18 => GeCmd::MultMatrix44(arr(p)),
        0x19 => GeCmd::MultMatrix43(arr(p)),
        0x1a => GeCmd::MultMatrix33(arr(p)),
        0x1b => GeCmd::Scale(arr(p)),
        0x1c => GeCmd::Translate(arr(p)),
        0x20 => GeCmd::Color(w as u16 & 0x7fff),
        0x21 => GeCmd::Normal([t10(w, 0), t10(w, 10), t10(w, 20)]),
        0x22 => GeCmd::TexCoord([lo(w), hi(w)]),
        0x23 => GeCmd::Vertex16([lo(w), hi(w), lo(p.get(1).copied().unwrap_or(0))]),
        0x24 => GeCmd::Vertex10([t10(w, 0), t10(w, 10), t10(w, 20)]),
        0x25 => GeCmd::VertexXY([lo(w), hi(w)]),
        0x26 => GeCmd::VertexXZ([lo(w), hi(w)]),
        0x27 => GeCmd::VertexYZ([lo(w), hi(w)]),
        0x28 => GeCmd::VertexDiff([t10(w, 0), t10(w, 10), t10(w, 20)]),
        0x29 => GeCmd::PolygonAttr(w),
        0x2a => GeCmd::TexImageParam(w),
        0x2b => GeCmd::TexPlttBase(w),
        0x30 => GeCmd::MaterialColor0(w),
        0x31 => GeCmd::MaterialColor1(w),
        0x32 => GeCmd::LightVector(w),
        0x33 => GeCmd::LightColor(w),
        0x34 => GeCmd::Shininess(p.to_vec()),
        0x40 => GeCmd::Begin(match w & 3 {
            0 => Primitive::Triangles,
            1 => Primitive::Quads,
            2 => Primitive::TriangleStrip,
            _ => Primitive::QuadStrip,
        }),
        0x41 => GeCmd::End,
        0x50 => GeCmd::SwapBuffers(w),
        0x60 => GeCmd::Viewport(w),
        0x70 => GeCmd::BoxTest([w, p[1], p[2]]),
        0x71 => GeCmd::PositionTest([w, p[1]]),
        0x72 => GeCmd::VectorTest(w),
        _ => GeCmd::Nop,
    }
}

impl DisplayList {
    /// Decode the packets of `data` (a multiple of 4 bytes). `base` is used in errors.
    pub fn parse(data: &[u8], base: usize) -> Result<Self> {
        if !data.len().is_multiple_of(4) {
            return Err(Error::invalid("display list size", base, data.len() as u64));
        }
        let r = Reader::new(data);
        let n = data.len() / 4;
        let mut i = 0;
        let mut packets = Vec::new();
        while i < n {
            let w = r.u32(i * 4)?;
            let codes = w.to_le_bytes();
            i += 1;
            let mut count = 0;
            let mut top = None;
            for (k, &c) in codes.iter().enumerate() {
                let words = param_words(c).ok_or(Error::invalid(
                    "geometry command",
                    base + (i - 1) * 4 + k,
                    c as u64,
                ))?;
                count += words;
                if c >= 0x10 {
                    top = Some(words);
                }
            }
            if i + count > n {
                return Err(Error::Truncated {
                    what: "display list parameters",
                    offset: base + i * 4,
                    need: count * 4,
                    have: (n - i) * 4,
                });
            }
            let params = (0..count).map(|k| r.u32((i + k) * 4).unwrap()).collect();
            i += count;
            let pad = top == Some(0) && i < n && r.u32(i * 4)? == 0;
            if pad {
                i += 1;
            }
            packets.push(Packet { codes, params, pad });
        }
        Ok(Self { packets })
    }

    /// Encoded size in bytes.
    pub fn size(&self) -> usize {
        self.packets
            .iter()
            .map(|p| 4 * (1 + p.params.len() + p.pad as usize))
            .sum()
    }

    /// Append the encoding.
    pub fn write(&self, out: &mut Vec<u8>) {
        for p in &self.packets {
            out.extend_from_slice(&p.codes);
            for w in &p.params {
                out.extend_from_slice(&w.to_le_bytes());
            }
            if p.pad {
                out.extend_from_slice(&[0; 4]);
            }
        }
    }

    /// The commands in order (NOP codes skipped).
    pub fn commands(&self) -> Vec<GeCmd> {
        let mut out = Vec::new();
        for p in &self.packets {
            let mut at = 0;
            for &c in &p.codes {
                let n = param_words(c).unwrap_or(0);
                if c != 0 {
                    out.push(decode_cmd(c, &p.params[at..at + n]));
                }
                at += n;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn packets_and_pad() {
        // Begin(tri), Normal, Vertex16 | Vertex16? keep simple: [Begin, Color, Vtx16, End] + pad
        let mut b = Vec::new();
        b.extend_from_slice(&[0x40, 0x20, 0x23, 0x41]);
        for w in [0u32, 0x7fff, 0x0010_0020, 0x0000_0030, 0] {
            b.extend_from_slice(&w.to_le_bytes());
        }
        let dl = DisplayList::parse(&b, 0).unwrap();
        assert_eq!(dl.packets.len(), 1);
        assert!(dl.packets[0].pad);
        let mut out = Vec::new();
        dl.write(&mut out);
        assert_eq!(out, b);
        let cmds = dl.commands();
        assert_eq!(cmds[0], GeCmd::Begin(Primitive::Triangles));
        assert_eq!(cmds[2], GeCmd::Vertex16([0x20, 0x10, 0x30]));
        assert_eq!(cmds[3], GeCmd::End);
    }

    #[test]
    fn rejects_undefined_and_truncated() {
        assert!(DisplayList::parse(&[0x0f, 0, 0, 0], 0).is_err());
        assert!(DisplayList::parse(&[0x23, 0, 0, 0, 1, 0, 0, 0], 0).is_err());
        assert!(DisplayList::parse(&[0x23, 0, 0], 0).is_err());
    }

    #[test]
    fn ten_bit_fields() {
        let w = (0x200u32) | (0x1ff << 10) | (0x3ff << 20);
        assert_eq!(decode_cmd(0x21, &[w]), GeCmd::Normal([-512, 511, -1]));
    }
}
