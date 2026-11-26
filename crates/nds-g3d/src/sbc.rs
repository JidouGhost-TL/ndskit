//! Structure Byte Code (SBC): the per-model bytecode tying nodes, matrices, materials and
//! shapes together.
//!
//! Source: G3D_BinaryFormat §3.2.1.7, table 3-18, and `res_struct.h` (`NNS_G3D_SBC_*`,
//! `NNS_G3D_SBCFLG_*`, `NNSG3dSbcNodeDescFlag`). Each command is one opcode byte whose low
//! 5 bits are the command and high 3 bits the option (`OPT`), followed by its operands.
#[allow(unused_imports)]
use crate::prelude::*;
use crate::{Error, Reader, Result};

pub const SBC_NOP: u8 = 0x00;
pub const SBC_RET: u8 = 0x01;
pub const SBC_NODE: u8 = 0x02;
pub const SBC_MTX: u8 = 0x03;
pub const SBC_MAT: u8 = 0x04;
pub const SBC_SHP: u8 = 0x05;
pub const SBC_NODEDESC: u8 = 0x06;
pub const SBC_BB: u8 = 0x07;
pub const SBC_BBY: u8 = 0x08;
pub const SBC_NODEMIX: u8 = 0x09;
pub const SBC_CALLDL: u8 = 0x0a;
pub const SBC_POSSCALE: u8 = 0x0b;
pub const SBC_ENVMAP: u8 = 0x0c;
pub const SBC_PRJMAP: u8 = 0x0d;

/// `NNS_G3D_SBC_NODEDESC_FLAG_MAYASSC_APPLY`.
pub const NODEDESC_FLAG_MAYASSC_APPLY: u8 = 0x01;
/// `NNS_G3D_SBC_NODEDESC_FLAG_MAYASSC_PARENT`.
pub const NODEDESC_FLAG_MAYASSC_PARENT: u8 = 0x02;

/// One blended matrix of a `NODEMIX`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixTerm {
    /// Matrix stack index holding the node's matrix.
    pub src_idx: u8,
    pub node_id: u8,
    /// Blend ratio, unsigned 0.8 fixed point.
    pub ratio: u8,
}

/// One decoded SBC command. `opt` is the high 3 bits of the opcode byte (0..=7), kept for
/// every command so the encoding is exact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SbcCmd {
    Nop {
        opt: u8,
    },
    Ret {
        opt: u8,
    },
    /// Following MAT/SHP commands belong to `node_id`; `visible` is the V bit (the whole
    /// second byte is kept).
    Node {
        opt: u8,
        node_id: u8,
        visibility: u8,
    },
    /// RestoreMtx from matrix stack `idx`.
    Mtx {
        opt: u8,
        idx: u8,
    },
    /// Send material `mat_id`. OPT 0: used once; 1: used again later; 2: used before, not again.
    Mat {
        opt: u8,
        mat_id: u8,
    },
    Shp {
        opt: u8,
        shp_id: u8,
    },
    /// Compute the modeling matrix of `node_id` (child of `parent_id`). OPT bit 0 → `dest`
    /// present, bit 1 → `src` present.
    NodeDesc {
        opt: u8,
        node_id: u8,
        parent_id: u8,
        flags: u8,
        dest: Option<u8>,
        src: Option<u8>,
    },
    /// Billboard (`y_only` for BBY).
    Billboard {
        opt: u8,
        y_only: bool,
        node_id: u8,
        dest: Option<u8>,
        src: Option<u8>,
    },
    /// Blend matrices into stack slot `dest` (weighted envelope).
    NodeMix {
        opt: u8,
        dest: u8,
        terms: Vec<MixTerm>,
    },
    /// Send the display list at `rel_addr` (relative to this command) of `size` bytes.
    CallDl {
        opt: u8,
        rel_addr: u32,
        size: u32,
    },
    /// OPT 0: multiply by posScale; OPT 1: by invPosScale.
    PosScale {
        opt: u8,
    },
    /// Environment-map texture matrix for `mat_id`.
    EnvMap {
        opt: u8,
        mat_id: u8,
        flag: u8,
    },
    /// Projection-map texture matrix for `mat_id`.
    PrjMap {
        opt: u8,
        mat_id: u8,
        flag: u8,
    },
}

impl SbcCmd {
    /// The opcode byte.
    pub fn opcode(&self) -> u8 {
        let (cmd, opt) = match self {
            Self::Nop { opt } => (SBC_NOP, *opt),
            Self::Ret { opt } => (SBC_RET, *opt),
            Self::Node { opt, .. } => (SBC_NODE, *opt),
            Self::Mtx { opt, .. } => (SBC_MTX, *opt),
            Self::Mat { opt, .. } => (SBC_MAT, *opt),
            Self::Shp { opt, .. } => (SBC_SHP, *opt),
            Self::NodeDesc { opt, .. } => (SBC_NODEDESC, *opt),
            Self::Billboard { opt, y_only, .. } => (if *y_only { SBC_BBY } else { SBC_BB }, *opt),
            Self::NodeMix { opt, .. } => (SBC_NODEMIX, *opt),
            Self::CallDl { opt, .. } => (SBC_CALLDL, *opt),
            Self::PosScale { opt } => (SBC_POSSCALE, *opt),
            Self::EnvMap { opt, .. } => (SBC_ENVMAP, *opt),
            Self::PrjMap { opt, .. } => (SBC_PRJMAP, *opt),
        };
        cmd | (opt << 5)
    }

    /// Append the encoding.
    pub fn write(&self, out: &mut Vec<u8>) {
        out.push(self.opcode());
        match self {
            Self::Nop { .. } | Self::Ret { .. } | Self::PosScale { .. } => {}
            Self::Node {
                node_id,
                visibility,
                ..
            } => out.extend_from_slice(&[*node_id, *visibility]),
            Self::Mtx { idx, .. } => out.push(*idx),
            Self::Mat { mat_id, .. } => out.push(*mat_id),
            Self::Shp { shp_id, .. } => out.push(*shp_id),
            Self::NodeDesc {
                node_id,
                parent_id,
                flags,
                dest,
                src,
                ..
            } => {
                out.extend_from_slice(&[*node_id, *parent_id, *flags]);
                out.extend(dest.iter().chain(src.iter()));
            }
            Self::Billboard {
                node_id, dest, src, ..
            } => {
                out.push(*node_id);
                out.extend(dest.iter().chain(src.iter()));
            }
            Self::NodeMix { dest, terms, .. } => {
                out.extend_from_slice(&[*dest, terms.len() as u8]);
                for t in terms {
                    out.extend_from_slice(&[t.src_idx, t.node_id, t.ratio]);
                }
            }
            Self::CallDl { rel_addr, size, .. } => {
                out.extend_from_slice(&rel_addr.to_le_bytes());
                out.extend_from_slice(&size.to_le_bytes());
            }
            Self::EnvMap { mat_id, flag, .. } | Self::PrjMap { mat_id, flag, .. } => {
                out.extend_from_slice(&[*mat_id, *flag])
            }
        }
    }
}

/// A model's SBC: the commands through `RET`, then any bytes before the material set
/// (alignment padding).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sbc {
    pub commands: Vec<SbcCmd>,
    pub pad: Vec<u8>,
}

impl Sbc {
    /// Decode `data` (the bytes from `ofsSbc` to `ofsMat`). `base` is used in errors.
    pub fn parse(data: &[u8], base: usize) -> Result<Self> {
        let r = Reader::new(data);
        let mut commands = Vec::new();
        let mut p = 0usize;
        loop {
            let op = r
                .u8(p)
                .map_err(|_| Error::invalid("SBC without RET", base + p, 0))?;
            let (cmd, opt) = (op & 0x1f, op >> 5);
            let at = p;
            p += 1;
            let c = match cmd {
                SBC_NOP => SbcCmd::Nop { opt },
                SBC_RET => SbcCmd::Ret { opt },
                SBC_NODE => {
                    p += 2;
                    SbcCmd::Node {
                        opt,
                        node_id: r.u8(at + 1)?,
                        visibility: r.u8(at + 2)?,
                    }
                }
                SBC_MTX => {
                    p += 1;
                    SbcCmd::Mtx {
                        opt,
                        idx: r.u8(at + 1)?,
                    }
                }
                SBC_MAT => {
                    p += 1;
                    SbcCmd::Mat {
                        opt,
                        mat_id: r.u8(at + 1)?,
                    }
                }
                SBC_SHP => {
                    p += 1;
                    SbcCmd::Shp {
                        opt,
                        shp_id: r.u8(at + 1)?,
                    }
                }
                SBC_NODEDESC => {
                    let node_id = r.u8(p)?;
                    let parent_id = r.u8(p + 1)?;
                    let flags = r.u8(p + 2)?;
                    p += 3;
                    let dest = if opt & 1 != 0 {
                        p += 1;
                        Some(r.u8(p - 1)?)
                    } else {
                        None
                    };
                    let src = if opt & 2 != 0 {
                        p += 1;
                        Some(r.u8(p - 1)?)
                    } else {
                        None
                    };
                    SbcCmd::NodeDesc {
                        opt,
                        node_id,
                        parent_id,
                        flags,
                        dest,
                        src,
                    }
                }
                SBC_BB | SBC_BBY => {
                    let node_id = r.u8(p)?;
                    p += 1;
                    let dest = if opt & 1 != 0 {
                        p += 1;
                        Some(r.u8(p - 1)?)
                    } else {
                        None
                    };
                    let src = if opt & 2 != 0 {
                        p += 1;
                        Some(r.u8(p - 1)?)
                    } else {
                        None
                    };
                    SbcCmd::Billboard {
                        opt,
                        y_only: cmd == SBC_BBY,
                        node_id,
                        dest,
                        src,
                    }
                }
                SBC_NODEMIX => {
                    let dest = r.u8(p)?;
                    let n = r.u8(p + 1)? as usize;
                    p += 2;
                    let mut terms = Vec::with_capacity(n);
                    for _ in 0..n {
                        let b = r.bytes(p, 3)?;
                        terms.push(MixTerm {
                            src_idx: b[0],
                            node_id: b[1],
                            ratio: b[2],
                        });
                        p += 3;
                    }
                    SbcCmd::NodeMix { opt, dest, terms }
                }
                SBC_CALLDL => {
                    let rel_addr = r.u32(p)?;
                    let size = r.u32(p + 4)?;
                    p += 8;
                    SbcCmd::CallDl {
                        opt,
                        rel_addr,
                        size,
                    }
                }
                SBC_POSSCALE => SbcCmd::PosScale { opt },
                SBC_ENVMAP | SBC_PRJMAP => {
                    let mat_id = r.u8(p)?;
                    let flag = r.u8(p + 1)?;
                    p += 2;
                    if cmd == SBC_ENVMAP {
                        SbcCmd::EnvMap { opt, mat_id, flag }
                    } else {
                        SbcCmd::PrjMap { opt, mat_id, flag }
                    }
                }
                _ => return Err(Error::invalid("SBC opcode", base + at, op as u64)),
            };
            if p > data.len() {
                return Err(Error::Truncated {
                    what: "SBC command",
                    offset: base + at,
                    need: p - at,
                    have: data.len() - at,
                });
            }
            let ret = matches!(c, SbcCmd::Ret { .. });
            commands.push(c);
            if ret {
                break;
            }
        }
        Ok(Self {
            commands,
            pad: data[p..].to_vec(),
        })
    }

    /// Encoded length of the commands (without `pad`).
    pub fn code_len(&self) -> usize {
        let mut v = Vec::new();
        for c in &self.commands {
            c.write(&mut v);
        }
        v.len()
    }

    /// Append the encoding plus `pad`.
    pub fn write(&self, out: &mut Vec<u8>) {
        for c in &self.commands {
            c.write(out);
        }
        out.extend_from_slice(&self.pad);
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn roundtrip_all_opcodes() {
        let cmds = vec![
            SbcCmd::Nop { opt: 0 },
            SbcCmd::NodeDesc {
                opt: 3,
                node_id: 1,
                parent_id: 0,
                flags: 2,
                dest: Some(4),
                src: Some(5),
            },
            SbcCmd::NodeDesc {
                opt: 0,
                node_id: 0,
                parent_id: 0,
                flags: 0,
                dest: None,
                src: None,
            },
            SbcCmd::Billboard {
                opt: 1,
                y_only: true,
                node_id: 2,
                dest: Some(3),
                src: None,
            },
            SbcCmd::Billboard {
                opt: 2,
                y_only: false,
                node_id: 2,
                dest: None,
                src: Some(3),
            },
            SbcCmd::NodeMix {
                opt: 0,
                dest: 7,
                terms: vec![
                    MixTerm {
                        src_idx: 1,
                        node_id: 2,
                        ratio: 128,
                    },
                    MixTerm {
                        src_idx: 2,
                        node_id: 3,
                        ratio: 128,
                    },
                ],
            },
            SbcCmd::PosScale { opt: 1 },
            SbcCmd::Node {
                opt: 0,
                node_id: 0,
                visibility: 1,
            },
            SbcCmd::Mtx { opt: 0, idx: 3 },
            SbcCmd::Mat { opt: 1, mat_id: 2 },
            SbcCmd::EnvMap {
                opt: 0,
                mat_id: 2,
                flag: 0,
            },
            SbcCmd::PrjMap {
                opt: 0,
                mat_id: 2,
                flag: 0,
            },
            SbcCmd::Shp { opt: 0, shp_id: 4 },
            SbcCmd::CallDl {
                opt: 0,
                rel_addr: 0x1234,
                size: 0x40,
            },
            SbcCmd::Ret { opt: 0 },
        ];
        let sbc = Sbc {
            commands: cmds,
            pad: vec![0, 0],
        };
        let mut out = Vec::new();
        sbc.write(&mut out);
        let back = Sbc::parse(&out, 0).unwrap();
        assert_eq!(back, sbc);
    }

    #[test]
    fn rejects_unknown_and_unterminated() {
        assert!(Sbc::parse(&[0x0e, 0x01], 0).is_err());
        assert!(Sbc::parse(&[0x00, 0x00], 0).is_err());
        assert!(Sbc::parse(&[0x02, 0x00], 0).is_err());
    }
}
