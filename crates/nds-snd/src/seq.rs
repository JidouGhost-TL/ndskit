//! The sequence command stream shared by SSEQ and SSAR.
//!
//! Opcodes are the `SND_MML_*` constants of NitroSDK `include/nitro/snd/common/mml.h`;
//! command meanings and value ranges are from the NITRO-Composer Sequence Data Manual
//! (§5 sequence commands, §6 extended commands, table 7-1). The manual documents the
//! text form only; the argument widths below follow the documented ranges and were
//! confirmed over the corpus (every reachable command decodes and re-encodes exactly):
//!
//! | opcode | command | arguments |
//! |---|---|---|
//! | `00`–`7F` | note (key = opcode) | velocity `u8`, length var-len |
//! | `80` / `81` | wait / prg | var-len |
//! | `93` | opentrack | track `u8`, offset `u24` |
//! | `94` / `95` | jump / call | offset `u24` |
//! | `A0` | `_r` prefix | opcode, fixed args, then `s16` min, `s16` max in place of the last arg |
//! | `A1` | `_v` prefix | opcode, fixed args, then variable number `u8` in place of the last arg |
//! | `A2` | `_if` prefix | any command |
//! | `B0`–`B6`, `B8`–`BD` | variable ops and compares | variable `u8`, value `s16` |
//! | `C0`–`D7` | parameter commands | one byte (`transpose` and `pitchbend` signed) |
//! | `E0` / `E1` / `E3` | mod_delay / tempo / sweep_pitch | `u16` / `u16` / `s16` |
//! | `FC` / `FD` / `FF` | loop_end / ret / fin | none |
//! | `FE` | alloctrack | track mask `u16` |
//!
//! Var-len numbers are big-endian 7-bit groups with the top bit set on every byte but
//! the last (the manual's maximum length, 268435455, is exactly 28 bits = 4 groups).
//! Offsets are relative to the start of the sequence data (the file's `baseOffset`).
//!
//! Sequence data has no command count: [`SeqData::decode`] follows control flow from
//! the entry points (opentrack, jump, call and the commands after each). Bytes no track
//! can reach are kept as [`SeqItem::Unreachable`] commands when they decode cleanly
//! (the converter leaves a `fin` after each track's closing loop jump) or as
//! [`SeqItem::Raw`] bytes (alignment padding), so the stream re-encodes byte-identically.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::error::{Result, SndError};
use alloc::collections::BTreeMap;

/// Offset to give items inserted by hand before [`SeqData::relayout`]: such items are
/// never branch targets.
pub const NEW_ITEM: u32 = u32::MAX;

/// Maximum decoded commands in one sequence data block.
pub const MAX_COMMANDS: usize = 1 << 22;

/// The value of a command's variable argument: a constant, a `_r` random range, or a
/// `_v` variable reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    Const(i32),
    /// `_r`: a random value in `min..=max`.
    Random {
        min: i16,
        max: i16,
    },
    /// `_v`: the value of variable `n` (0–15 local, 16–31 global).
    Variable(u8),
}

impl Value {
    /// The constant, if this is one.
    pub fn constant(self) -> Option<i32> {
        match self {
            Value::Const(v) => Some(v),
            _ => None,
        }
    }
}

/// How a constant argument is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgKind {
    U8,
    S8,
    U16,
    S16,
    VarLen,
}

impl ArgKind {
    fn range(self) -> (i64, i64) {
        match self {
            ArgKind::U8 => (0, 0xff),
            ArgKind::S8 => (-0x80, 0x7f),
            ArgKind::U16 => (0, 0xffff),
            ArgKind::S16 => (-0x8000, 0x7fff),
            ArgKind::VarLen => (0, 0x0fff_ffff),
        }
    }
}

macro_rules! param_ops {
    ($($name:ident = $op:literal, $kind:ident, $mml:literal;)*) => {
        /// Single-argument parameter commands (`C0`–`D7`, `E0`, `E1`, `E3`).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ParamOp { $($name),* }

        impl ParamOp {
            pub const ALL: &'static [ParamOp] = &[$(ParamOp::$name),*];
            pub fn opcode(self) -> u8 { match self { $(ParamOp::$name => $op),* } }
            pub fn kind(self) -> ArgKind { match self { $(ParamOp::$name => ArgKind::$kind),* } }
            /// The text sequence command name.
            pub fn mml(self) -> &'static str { match self { $(ParamOp::$name => $mml),* } }
            pub fn from_opcode(op: u8) -> Option<Self> {
                match op { $($op => Some(ParamOp::$name),)* _ => None }
            }
        }
    };
}

param_ops! {
    Pan = 0xc0, U8, "pan";
    Volume = 0xc1, U8, "volume";
    MainVolume = 0xc2, U8, "main_volume";
    Transpose = 0xc3, S8, "transpose";
    PitchBend = 0xc4, S8, "pitchbend";
    BendRange = 0xc5, U8, "bendrange";
    Priority = 0xc6, U8, "prio";
    NoteWait = 0xc7, U8, "notewait";
    Tie = 0xc8, U8, "tie";
    Porta = 0xc9, U8, "porta";
    ModDepth = 0xca, U8, "mod_depth";
    ModSpeed = 0xcb, U8, "mod_speed";
    ModType = 0xcc, U8, "mod_type";
    ModRange = 0xcd, U8, "mod_range";
    PortaSwitch = 0xce, U8, "porta_sw";
    PortaTime = 0xcf, U8, "porta_time";
    Attack = 0xd0, U8, "attack";
    Decay = 0xd1, U8, "decay";
    Sustain = 0xd2, U8, "sustain";
    Release = 0xd3, U8, "release";
    LoopStart = 0xd4, U8, "loop_start";
    Volume2 = 0xd5, U8, "volume2";
    PrintVar = 0xd6, U8, "printvar";
    Mute = 0xd7, U8, "mute";
    ModDelay = 0xe0, U16, "mod_delay";
    Tempo = 0xe1, U16, "tempo";
    SweepPitch = 0xe3, S16, "sweep_pitch";
}

macro_rules! var_ops {
    ($($name:ident = $op:literal, $mml:literal;)*) => {
        /// Variable arithmetic and compare commands (`B0`–`B6`, `B8`–`BD`).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum VarOp { $($name),* }

        impl VarOp {
            pub fn opcode(self) -> u8 { match self { $(VarOp::$name => $op),* } }
            pub fn mml(self) -> &'static str { match self { $(VarOp::$name => $mml),* } }
            pub fn from_opcode(op: u8) -> Option<Self> {
                match op { $($op => Some(VarOp::$name),)* _ => None }
            }
        }
    };
}

var_ops! {
    Set = 0xb0, "setvar";
    Add = 0xb1, "addvar";
    Sub = 0xb2, "subvar";
    Mul = 0xb3, "mulvar";
    Div = 0xb4, "divvar";
    Shift = 0xb5, "shiftvar";
    Rand = 0xb6, "randvar";
    CmpEq = 0xb8, "cmp_eq";
    CmpGe = 0xb9, "cmp_ge";
    CmpGt = 0xba, "cmp_gt";
    CmpLe = 0xbb, "cmp_le";
    CmpLt = 0xbc, "cmp_lt";
    CmpNe = 0xbd, "cmp_ne";
}

/// One sequence command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Note on: `key` 0–127, `velocity`, `length` in ticks.
    Note {
        key: u8,
        velocity: u8,
        length: Value,
    },
    Wait(Value),
    Program(Value),
    /// Start `track` at `offset`.
    OpenTrack {
        track: u8,
        offset: u32,
    },
    Jump(u32),
    Call(u32),
    /// `_if`: run the command only when the last compare was true.
    If(Box<Command>),
    Var {
        op: VarOp,
        var: u8,
        value: Value,
    },
    Param {
        op: ParamOp,
        value: Value,
    },
    LoopEnd,
    Return,
    AllocTrack(u16),
    Fin,
}

impl Command {
    /// The text sequence command name (`_r`/`_v`/`_if` suffixes included).
    pub fn mml(&self) -> String {
        let suffix = |v: &Value| match v {
            Value::Const(_) => "",
            Value::Random { .. } => "_r",
            Value::Variable(_) => "_v",
        };
        match self {
            Command::Note { key, length, .. } => format!("{}{}", note_name(*key), suffix(length)),
            Command::Wait(v) => format!("wait{}", suffix(v)),
            Command::Program(v) => format!("prg{}", suffix(v)),
            Command::OpenTrack { .. } => "opentrack".into(),
            Command::Jump(_) => "jump".into(),
            Command::Call(_) => "call".into(),
            Command::If(c) => format!("{}_if", c.mml()),
            Command::Var { op, value, .. } => format!("{}{}", op.mml(), suffix(value)),
            Command::Param { op, value } => match (op, value) {
                (ParamOp::NoteWait, Value::Const(v)) => if *v != 0 {
                    "notewait_on"
                } else {
                    "notewait_off"
                }
                .into(),
                (ParamOp::Tie, Value::Const(v)) => if *v != 0 { "tieon" } else { "tieoff" }.into(),
                (ParamOp::PortaSwitch, Value::Const(v)) => {
                    if *v != 0 { "porta_on" } else { "porta_off" }.into()
                }
                _ => format!("{}{}", op.mml(), suffix(value)),
            },
            Command::LoopEnd => "loop_end".into(),
            Command::Return => "ret".into(),
            Command::AllocTrack(_) => "alloctrack".into(),
            Command::Fin => "fin".into(),
        }
    }

    /// The arguments in text-sequence form (`_r` as `min, max`, `_v` as the variable
    /// number); branch targets print as `L_<offset>` labels.
    pub fn args_text(&self) -> String {
        let val = |v: &Value| match v {
            Value::Const(c) => c.to_string(),
            Value::Random { min, max } => format!("{min}, {max}"),
            Value::Variable(n) => n.to_string(),
        };
        match self {
            Command::Note {
                velocity, length, ..
            } => format!("{velocity}, {}", val(length)),
            Command::Wait(v) | Command::Program(v) => val(v),
            Command::OpenTrack { track, offset } => format!("{track}, L_{offset:06x}"),
            Command::Jump(t) | Command::Call(t) => format!("L_{t:06x}"),
            Command::If(c) => c.args_text(),
            Command::Var { var, value, .. } => format!("{var}, {}", val(value)),
            Command::Param {
                op: ParamOp::NoteWait | ParamOp::Tie | ParamOp::PortaSwitch,
                value: Value::Const(_),
            } => String::new(),
            Command::Param { value, .. } => val(value),
            Command::AllocTrack(m) => format!("{m:#06x}"),
            Command::LoopEnd | Command::Return | Command::Fin => String::new(),
        }
    }

    /// The branch target, if any (jump, call, opentrack, possibly under `_if`).
    pub fn target(&self) -> Option<u32> {
        match self {
            Command::Jump(t) | Command::Call(t) => Some(*t),
            Command::OpenTrack { offset, .. } => Some(*offset),
            Command::If(c) => c.target(),
            _ => None,
        }
    }

    fn target_mut(&mut self) -> Option<&mut u32> {
        match self {
            Command::Jump(t) | Command::Call(t) => Some(t),
            Command::OpenTrack { offset, .. } => Some(offset),
            Command::If(c) => c.target_mut(),
            _ => None,
        }
    }

    /// True when execution never continues with the next command.
    fn ends_flow(&self) -> bool {
        matches!(self, Command::Fin | Command::Jump(_) | Command::Return)
    }

    /// Encode, appending to `out`.
    pub fn encode(&self, out: &mut Vec<u8>) -> Result<()> {
        match self {
            Command::Note {
                key,
                velocity,
                length,
            } => {
                if *key > 0x7f {
                    return Err(SndError::Malformed(format!("note key {key} above 127")));
                }
                encode_valued(out, *key, &[*velocity], ArgKind::VarLen, *length)
            }
            Command::Wait(v) => encode_valued(out, 0x80, &[], ArgKind::VarLen, *v),
            Command::Program(v) => encode_valued(out, 0x81, &[], ArgKind::VarLen, *v),
            Command::OpenTrack { track, offset } => {
                out.extend_from_slice(&[0x93, *track]);
                put_u24(out, *offset)
            }
            Command::Jump(t) => {
                out.push(0x94);
                put_u24(out, *t)
            }
            Command::Call(t) => {
                out.push(0x95);
                put_u24(out, *t)
            }
            Command::If(c) => {
                if matches!(**c, Command::If(_)) {
                    return Err(SndError::Malformed("nested _if".into()));
                }
                out.push(0xa2);
                c.encode(out)
            }
            Command::Var { op, var, value } => {
                encode_valued(out, op.opcode(), &[*var], ArgKind::S16, *value)
            }
            Command::Param { op, value } => encode_valued(out, op.opcode(), &[], op.kind(), *value),
            Command::LoopEnd => {
                out.push(0xfc);
                Ok(())
            }
            Command::Return => {
                out.push(0xfd);
                Ok(())
            }
            Command::AllocTrack(m) => {
                out.push(0xfe);
                out.extend_from_slice(&m.to_le_bytes());
                Ok(())
            }
            Command::Fin => {
                out.push(0xff);
                Ok(())
            }
        }
    }

    /// Decode the command at `off`; returns it and its encoded length.
    pub fn decode(data: &[u8], off: usize) -> Result<(Command, usize)> {
        let mut r = Reader { data, pos: off };
        let cmd = decode_one(&mut r, false)?;
        Ok((cmd, r.pos - off))
    }
}

/// `cn4` style note names (octave -1 starts at key 0; key 60 is `cn4`).
pub fn note_name(key: u8) -> String {
    const N: [&str; 12] = [
        "cn", "cs", "dn", "ds", "en", "fn", "fs", "gn", "gs", "an", "as", "bn",
    ];
    let oct = key as i32 / 12 - 1;
    if oct < 0 {
        format!("{}m1", N[key as usize % 12])
    } else {
        format!("{}{}", N[key as usize % 12], oct)
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn u8(&mut self) -> Result<u8> {
        let b = *self.data.get(self.pos).ok_or(SndError::Truncated {
            what: "sequence command",
            offset: self.pos,
            need: 1,
        })?;
        self.pos += 1;
        Ok(b)
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes([self.u8()?, self.u8()?]))
    }

    fn u24(&mut self) -> Result<u32> {
        let (a, b, c) = (self.u8()?, self.u8()?, self.u8()?);
        Ok(u32::from_le_bytes([a, b, c, 0]))
    }

    fn varlen(&mut self) -> Result<u32> {
        let start = self.pos;
        let mut v = 0u32;
        for i in 0..4 {
            let b = self.u8()?;
            if i == 0 && b == 0x80 {
                return Err(SndError::InvalidField {
                    what: "non-minimal var-len number",
                    offset: start,
                    value: b.into(),
                });
            }
            v = (v << 7) | (b & 0x7f) as u32;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(SndError::InvalidField {
            what: "var-len number longer than 4 bytes",
            offset: start,
            value: v.into(),
        })
    }

    fn arg(&mut self, kind: ArgKind) -> Result<i32> {
        Ok(match kind {
            ArgKind::U8 => self.u8()? as i32,
            ArgKind::S8 => self.u8()? as i8 as i32,
            ArgKind::U16 => self.u16()? as i32,
            ArgKind::S16 => self.u16()? as i16 as i32,
            ArgKind::VarLen => self.varlen()? as i32,
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Plain,
    Random,
    Variable,
}

fn decode_value(r: &mut Reader, mode: Mode, kind: ArgKind) -> Result<Value> {
    Ok(match mode {
        Mode::Plain => Value::Const(r.arg(kind)?),
        Mode::Random => Value::Random {
            min: r.u16()? as i16,
            max: r.u16()? as i16,
        },
        Mode::Variable => Value::Variable(r.u8()?),
    })
}

fn decode_one(r: &mut Reader, in_if: bool) -> Result<Command> {
    let at = r.pos;
    let op = r.u8()?;
    let (op, mode) = match op {
        0xa0 => (r.u8()?, Mode::Random),
        0xa1 => (r.u8()?, Mode::Variable),
        0xa2 if !in_if => return Ok(Command::If(Box::new(decode_one(r, true)?))),
        _ => (op, Mode::Plain),
    };
    let not_valued = |r: &Reader| {
        if mode != Mode::Plain {
            Err(SndError::InvalidField {
                what: "_r/_v prefix on a command without a value",
                offset: at,
                value: op.into(),
            })
        } else {
            Ok(r.pos)
        }
    };
    let cmd = match op {
        0x00..=0x7f => {
            let velocity = r.u8()?;
            Command::Note {
                key: op,
                velocity,
                length: decode_value(r, mode, ArgKind::VarLen)?,
            }
        }
        0x80 => Command::Wait(decode_value(r, mode, ArgKind::VarLen)?),
        0x81 => Command::Program(decode_value(r, mode, ArgKind::VarLen)?),
        0x93 => {
            not_valued(r)?;
            Command::OpenTrack {
                track: r.u8()?,
                offset: r.u24()?,
            }
        }
        0x94 => {
            not_valued(r)?;
            Command::Jump(r.u24()?)
        }
        0x95 => {
            not_valued(r)?;
            Command::Call(r.u24()?)
        }
        0xfc => {
            not_valued(r)?;
            Command::LoopEnd
        }
        0xfd => {
            not_valued(r)?;
            Command::Return
        }
        0xfe => {
            not_valued(r)?;
            Command::AllocTrack(r.u16()?)
        }
        0xff => {
            not_valued(r)?;
            Command::Fin
        }
        _ => {
            if let Some(vop) = VarOp::from_opcode(op) {
                let var = r.u8()?;
                Command::Var {
                    op: vop,
                    var,
                    value: decode_value(r, mode, ArgKind::S16)?,
                }
            } else if let Some(pop) = ParamOp::from_opcode(op) {
                Command::Param {
                    op: pop,
                    value: decode_value(r, mode, pop.kind())?,
                }
            } else {
                return Err(SndError::InvalidField {
                    what: "unknown sequence opcode",
                    offset: at,
                    value: op.into(),
                });
            }
        }
    };
    Ok(cmd)
}

fn put_u24(out: &mut Vec<u8>, v: u32) -> Result<()> {
    if v > 0xff_ffff {
        return Err(SndError::Malformed(format!(
            "offset {v:#x} exceeds 24 bits"
        )));
    }
    out.extend_from_slice(&v.to_le_bytes()[..3]);
    Ok(())
}

fn put_varlen(out: &mut Vec<u8>, v: u32) {
    let mut groups = vec![(v & 0x7f) as u8];
    let mut rest = v >> 7;
    while rest > 0 {
        groups.push((rest & 0x7f) as u8 | 0x80);
        rest >>= 7;
    }
    out.extend(groups.iter().rev());
}

fn encode_valued(out: &mut Vec<u8>, op: u8, fixed: &[u8], kind: ArgKind, v: Value) -> Result<()> {
    match v {
        Value::Const(c) => {
            let (lo, hi) = kind.range();
            if (c as i64) < lo || (c as i64) > hi {
                return Err(SndError::Malformed(format!(
                    "value {c} out of range for opcode {op:#04x}"
                )));
            }
            out.push(op);
            out.extend_from_slice(fixed);
            match kind {
                ArgKind::U8 | ArgKind::S8 => out.push(c as u8),
                ArgKind::U16 | ArgKind::S16 => out.extend_from_slice(&(c as u16).to_le_bytes()),
                ArgKind::VarLen => put_varlen(out, c as u32),
            }
        }
        Value::Random { min, max } => {
            out.extend_from_slice(&[0xa0, op]);
            out.extend_from_slice(fixed);
            out.extend_from_slice(&min.to_le_bytes());
            out.extend_from_slice(&max.to_le_bytes());
        }
        Value::Variable(n) => {
            out.extend_from_slice(&[0xa1, op]);
            out.extend_from_slice(fixed);
            out.push(n);
        }
    }
    Ok(())
}

/// Classify the unreachable bytes `start..end`: when they decode linearly into whole
/// commands ending in `fin` (optionally followed by zero padding), keep them typed;
/// otherwise keep them raw. Either way they re-encode to the same bytes.
fn push_unreachable(items: &mut Vec<SeqItem>, data: &[u8], start: u32, end: u32) {
    let region = &data[start as usize..end as usize];
    let body = region.len() - region.iter().rev().take_while(|&&b| b == 0).count();
    let mut cmds = Vec::new();
    let mut p = 0usize;
    let mut ok = body > 0;
    while ok && p < body {
        match Command::decode(&region[..body], p) {
            Ok((c, n)) => {
                let mut re = Vec::new();
                ok = c.encode(&mut re).is_ok() && re == region[p..p + n];
                cmds.push((start + p as u32, c));
                p += n;
            }
            Err(_) => ok = false,
        }
    }
    ok = ok && p == body && matches!(cmds.last(), Some((_, Command::Fin)));
    if !ok {
        items.push(SeqItem::Raw {
            offset: start,
            bytes: region.to_vec(),
        });
        return;
    }
    items.extend(
        cmds.into_iter()
            .map(|(offset, command)| SeqItem::Unreachable { offset, command }),
    );
    if body < region.len() {
        items.push(SeqItem::Raw {
            offset: start + body as u32,
            bytes: region[body..].to_vec(),
        });
    }
}

/// One element of a decoded sequence data block, in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeqItem {
    /// A reachable command at `offset`.
    Command { offset: u32, command: Command },
    /// A well-formed command no track can reach (typically the `wait`/`fin` the
    /// converter leaves after a track's final loop jump).
    Unreachable { offset: u32, command: Command },
    /// Bytes no track can reach that are not whole commands (alignment padding), kept
    /// verbatim.
    Raw { offset: u32, bytes: Vec<u8> },
}

impl SeqItem {
    pub fn offset(&self) -> u32 {
        match self {
            SeqItem::Command { offset, .. }
            | SeqItem::Unreachable { offset, .. }
            | SeqItem::Raw { offset, .. } => *offset,
        }
    }
}

/// A decoded sequence data block: every byte is covered by exactly one item.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeqData {
    pub items: Vec<SeqItem>,
    /// Byte length of the block as decoded.
    pub len: u32,
}

impl SeqData {
    /// Decode by following control flow from `entries` (offsets of track-0 starts).
    pub fn decode(data: &[u8], entries: &[u32]) -> Result<Self> {
        let mut cmds: BTreeMap<u32, (Command, u32)> = BTreeMap::new();
        let mut work: Vec<u32> = entries.to_vec();
        while let Some(off) = work.pop() {
            if cmds.contains_key(&off) {
                continue;
            }
            if off as usize >= data.len() {
                return Err(SndError::InvalidField {
                    what: "sequence offset past the data",
                    offset: off as usize,
                    value: data.len() as u64,
                });
            }
            if cmds.len() >= MAX_COMMANDS {
                return Err(SndError::ResourceLimit {
                    what: "sequence commands",
                    value: cmds.len() as u64,
                });
            }
            let (cmd, len) = Command::decode(data, off as usize)?;
            let next = off + len as u32;
            if let Some(t) = cmd.target() {
                work.push(t);
            }
            if !cmd.ends_flow() || matches!(cmd, Command::If(_)) {
                if (next as usize) < data.len() {
                    work.push(next);
                } else if !matches!(cmd, Command::If(_)) {
                    return Err(SndError::Malformed(format!(
                        "command at {off:#x} runs off the end of the sequence data"
                    )));
                }
            }
            cmds.insert(off, (cmd, len as u32));
        }
        let mut items = Vec::with_capacity(cmds.len() + 4);
        let mut pos = 0u32;
        for (off, (cmd, len)) in cmds {
            if off < pos {
                return Err(SndError::Malformed(format!(
                    "command at {off:#x} overlaps the command before it"
                )));
            }
            if off > pos {
                push_unreachable(&mut items, data, pos, off);
            }
            items.push(SeqItem::Command {
                offset: off,
                command: cmd,
            });
            pos = off + len;
        }
        if (pos as usize) < data.len() {
            push_unreachable(&mut items, data, pos, data.len() as u32);
        }
        Ok(SeqData {
            items,
            len: data.len() as u32,
        })
    }

    /// Re-encode; byte-identical to the decoded input when unmodified.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(self.len as usize);
        for item in &self.items {
            if out.len() != item.offset() as usize {
                return Err(SndError::Malformed(format!(
                    "item at {:#x} does not follow the previous one (at {:#x}); call relayout",
                    item.offset(),
                    out.len()
                )));
            }
            match item {
                SeqItem::Command { command, .. } | SeqItem::Unreachable { command, .. } => {
                    command.encode(&mut out)?
                }
                SeqItem::Raw { bytes, .. } => out.extend_from_slice(bytes),
            }
        }
        Ok(out)
    }

    /// After editing items, recompute every offset and retarget branches, so that
    /// [`encode`](Self::encode) succeeds. Existing items keep their old offsets as
    /// identities (branch targets and `entries`, the track-0 starts, must name one and
    /// are remapped); inserted items take [`NEW_ITEM`].
    pub fn relayout(&mut self, entries: &mut [u32]) -> Result<()> {
        let mut map = BTreeMap::new();
        let mut pos = 0u32;
        let mut scratch = Vec::new();
        for item in &self.items {
            if item.offset() != NEW_ITEM && map.insert(item.offset(), pos).is_some() {
                return Err(SndError::Malformed(format!(
                    "two items claim offset {:#x}",
                    item.offset()
                )));
            }
            scratch.clear();
            match item {
                SeqItem::Command { command, .. } | SeqItem::Unreachable { command, .. } => {
                    command.encode(&mut scratch)?
                }
                SeqItem::Raw { bytes, .. } => scratch.extend_from_slice(bytes),
            }
            pos += scratch.len() as u32;
        }
        let lookup = |t: u32| {
            map.get(&t).copied().ok_or_else(|| {
                SndError::Malformed(format!("branch target {t:#x} is not an item start"))
            })
        };
        let mut new_items = self.items.clone();
        let mut pos = 0u32;
        for item in &mut new_items {
            let here = pos;
            scratch.clear();
            match item {
                SeqItem::Command { command, .. } | SeqItem::Unreachable { command, .. } => {
                    command.encode(&mut scratch)?
                }
                SeqItem::Raw { bytes, .. } => scratch.extend_from_slice(bytes),
            }
            pos += scratch.len() as u32;
            match item {
                SeqItem::Command { offset, command } | SeqItem::Unreachable { offset, command } => {
                    *offset = here;
                    if let Some(t) = command.target_mut() {
                        *t = lookup(*t)?;
                    }
                }
                SeqItem::Raw { offset, .. } => *offset = here,
            }
        }
        for e in entries.iter_mut() {
            *e = lookup(*e)?;
        }
        self.items = new_items;
        self.len = pos;
        Ok(())
    }

    /// Index of the item starting at `offset`.
    pub fn index_of(&self, offset: u32) -> Option<usize> {
        self.items
            .binary_search_by_key(&offset, |i| i.offset())
            .ok()
    }

    /// Text-sequence style listing: one command per line, `L_<offset>:` labels on
    /// branch targets and `entries`, unreachable commands commented out, raw bytes as
    /// `.byte` lines.
    pub fn to_text(&self, entries: &[u32]) -> String {
        use alloc::collections::BTreeSet;
        use core::fmt::Write;
        let mut labels: BTreeSet<u32> = entries.iter().copied().collect();
        for item in &self.items {
            if let SeqItem::Command { command, .. } | SeqItem::Unreachable { command, .. } = item {
                labels.extend(command.target());
            }
        }
        let mut out = String::new();
        for item in &self.items {
            let off = item.offset();
            if labels.contains(&off) {
                let _ = writeln!(out, "L_{off:06x}:");
            }
            match item {
                SeqItem::Command { command, .. } => {
                    let _ = writeln!(out, "    {:<16} {}", command.mml(), command.args_text());
                }
                SeqItem::Unreachable { command, .. } => {
                    let _ = writeln!(
                        out,
                        "    ; unreachable: {} {}",
                        command.mml(),
                        command.args_text()
                    );
                }
                SeqItem::Raw { bytes, .. } => {
                    let hex: Vec<String> = bytes.iter().map(|b| format!("{b:#04x}")).collect();
                    let _ = writeln!(out, "    .byte {}", hex.join(", "));
                }
            }
        }
        out
    }

    /// The commands only, with their offsets.
    pub fn commands(&self) -> impl Iterator<Item = (u32, &Command)> {
        self.items.iter().filter_map(|i| match i {
            SeqItem::Command { offset, command } => Some((*offset, command)),
            _ => None,
        })
    }
}
