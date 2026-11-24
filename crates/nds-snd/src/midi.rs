//! Standard MIDI File export of sequences.
//!
//! The sequence is *played*, not transliterated: every track is run with its own
//! program counter, call stack and loop stack from the start offset, and what it plays
//! becomes MIDI events. The mapping follows the NITRO-Composer Sequence Data Manual,
//! which defines the opposite direction (SMF → sequence): timebase 48 per quarter note
//! (§2.1), MIDI channel `n+1` for track `n` (§3.2.2), and the control-change table of
//! §7.2. It is lossy by nature; what is kept and what is not:
//!
//! | sequence command | MIDI |
//! |---|---|
//! | note (`transpose` applied, clamped to 0–127) | note on / note off after `length` (a 0 length, "play the wave to its end", becomes 1 tick) |
//! | `wait`, note with `notewait_on` | delta time |
//! | `prg x` | program change `x & 127`, preceded by bank select (CC 0) `x >> 7` when `x > 127` |
//! | `tempo x` | set-tempo meta on the conductor track (60 000 000 / x µs per quarter) |
//! | `pitchbend x` | pitch bend `8192 + 64·x` |
//! | `bendrange x` | RPN 0 (CC 101 = 0, CC 100 = 0, CC 6 = x) |
//! | `volume`, `volume2`, `main_volume`, `pan` | CC 7, CC 11, CC 12, CC 10 |
//! | `mod_depth`, `mod_speed`, `mod_type`, `mod_range`, `mod_delay` | CC 1, 21, 22, 23, 26 (or CC 27 = delay / 10 when the delay exceeds 127) |
//! | `porta`, `porta_time`, `porta_on`/`porta_off` | CC 84, CC 5, CC 65 (127 / 0) |
//! | `sweep_pitch x` | CC 28 = x + 64 (clamped) |
//! | `attack`/`decay`/`sustain`/`release` | CC 85–88 (`-1`, "use the bank's value", is dropped) |
//! | `prio` | CC 14 |
//! | `setvar 0..3` (values 0–127) | CC 16–19 |
//! | `loop_start n` / `loop_end` | unrolled `n` passes; `n = 0` (infinite) plays once, marked by CC 89 = 0 and CC 90 plus markers `loop_start` / `loop_end`, and ends the track |
//! | `jump` back to an already played position | markers `loop_start` (at the target's time) / `loop_end`, CC 89 = 0 / CC 90, and ends the track |
//! | `call` / `ret` | followed (nesting capped like the driver's 3 levels) |
//! | `_r` values | the midpoint of the range |
//! | `_v` values, `setvar`…`randvar`, `cmp_*`, `_if` | simulated (variables start at -1, `randvar` takes the midpoint, the compare flag starts true); tracks run one after another, so cross-track variable timing is approximate |
//! | `tieon` | notes sustain until the next note or `tieoff` |
//! | `mute`, `printvar`, `alloctrack`, `notewait_*` | no MIDI event (`notewait` still affects timing) |
//!
//! MIDI channel 10 (track 9) is the General MIDI drum channel in most players, and bank
//! programs are not General MIDI instruments; both are inherent to the export.

use crate::error::{Result, SndError};
use crate::seq::{Command, ParamOp, SeqData, SeqItem, Value, VarOp};
use crate::{Ssar, Sseq};
use std::collections::HashMap;

/// Ticks per quarter note (Sequence Data Manual §2.1).
pub const TIMEBASE: u16 = 48;

/// Limits for the playback that produces the MIDI file.
#[derive(Debug, Clone, Copy)]
pub struct ExportOptions {
    /// Stop every track at this tick.
    pub max_ticks: u64,
    /// Stop a track after this many executed commands.
    pub max_steps: u64,
    /// Call / loop nesting limit (the driver allows 3).
    pub max_depth: usize,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            max_ticks: TIMEBASE as u64 * 4 * 2000,
            max_steps: 2_000_000,
            max_depth: 3,
        }
    }
}

/// Export an SSEQ (track 0 starts at offset 0).
pub fn sseq_to_smf(s: &Sseq) -> Result<Vec<u8>> {
    seq_to_smf(&s.data, 0, &ExportOptions::default())
}

/// Export sequence `index` of an SSAR.
pub fn ssar_to_smf(s: &Ssar, index: usize) -> Result<Vec<u8>> {
    let off = s
        .entries
        .get(index)
        .and_then(|e| e.offset)
        .ok_or_else(|| SndError::Malformed(format!("SSAR has no sequence {index}")))?;
    seq_to_smf(&s.data, off, &ExportOptions::default())
}

struct Ev {
    tick: u64,
    /// Order at equal ticks: note-offs (0) before everything else (1).
    prio: u8,
    seq: u64,
    bytes: Vec<u8>,
}

/// Events of one MIDI track, encoded as they will be written (status byte first).
#[derive(Default)]
struct TrackOut {
    events: Vec<Ev>,
    counter: u64,
}

impl TrackOut {
    fn push(&mut self, tick: u64, prio: u8, bytes: &[u8]) {
        self.counter += 1;
        self.events.push(Ev {
            tick,
            prio,
            seq: self.counter,
            bytes: bytes.to_vec(),
        });
    }

    fn meta(&mut self, tick: u64, kind: u8, payload: &[u8]) {
        let mut b = vec![0xff, kind];
        put_vlq(&mut b, payload.len() as u32);
        b.extend_from_slice(payload);
        self.push(tick, 1, &b);
    }

    fn has_meta(&self, kind: u8) -> bool {
        self.events
            .iter()
            .any(|e| e.bytes[0] == 0xff && e.bytes[1] == kind)
    }

    fn chunk(mut self) -> Vec<u8> {
        self.events.sort_by_key(|e| (e.tick, e.prio, e.seq));
        let mut body = Vec::new();
        let mut last = 0u64;
        for e in &self.events {
            put_vlq(&mut body, (e.tick - last).min(0x0fff_ffff) as u32);
            last = e.tick;
            body.extend_from_slice(&e.bytes);
        }
        body.extend_from_slice(&[0x00, 0xff, 0x2f, 0x00]);
        let mut out = b"MTrk".to_vec();
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(&body);
        out
    }
}

fn put_vlq(out: &mut Vec<u8>, v: u32) {
    let mut groups = vec![(v & 0x7f) as u8];
    let mut rest = v >> 7;
    while rest > 0 {
        groups.push((rest & 0x7f) as u8 | 0x80);
        rest >>= 7;
    }
    out.extend(groups.iter().rev());
}

fn clamp7(v: i32) -> u8 {
    v.clamp(0, 127) as u8
}

struct TrackState {
    pc: u32,
    tick: u64,
    calls: Vec<u32>,
    /// (loop body start, count, passes done).
    loops: Vec<(u32, u8, u8)>,
    note_wait: bool,
    tie_mode: bool,
    tie: Option<u8>,
    transpose: i32,
    cmp: bool,
    first_seen: HashMap<u32, u64>,
}

enum Flow {
    Continue,
    Stop,
}

struct Machine<'a> {
    data: &'a SeqData,
    opts: ExportOptions,
    vars: [i32; 32],
    conductor: TrackOut,
    tracks: HashMap<u8, TrackOut>,
    pending: Vec<(u8, u32, u64)>,
}

impl Machine<'_> {
    fn value(&self, v: Value) -> i32 {
        match v {
            Value::Const(c) => c,
            Value::Random { min, max } => (min as i32 + max as i32) / 2,
            Value::Variable(n) => self.vars.get(n as usize).copied().unwrap_or(0),
        }
    }

    fn run_track(&mut self, no: u8, start: u32, tick: u64) -> Result<()> {
        let mut st = TrackState {
            pc: start,
            tick,
            calls: Vec::new(),
            loops: Vec::new(),
            note_wait: true,
            tie_mode: false,
            tie: None,
            transpose: 0,
            cmp: true,
            first_seen: HashMap::new(),
        };
        let mut out = self.tracks.remove(&no).unwrap_or_default();
        if out.events.is_empty() {
            out.meta(0, 0x03, format!("Track {no}").as_bytes());
        }
        let ch = no & 0x0f;
        let mut steps = 0u64;
        while steps < self.opts.max_steps && st.tick <= self.opts.max_ticks {
            steps += 1;
            let idx = self.data.index_of(st.pc).ok_or_else(|| {
                SndError::Malformed(format!("track {no} reached {:#x}, not a command", st.pc))
            })?;
            let SeqItem::Command { command, .. } = &self.data.items[idx] else {
                return Err(SndError::Malformed(format!(
                    "track {no} ran into unreachable data at {:#x}",
                    st.pc
                )));
            };
            st.first_seen.entry(st.pc).or_insert(st.tick);
            let next = self
                .data
                .items
                .get(idx + 1)
                .map_or(self.data.len, |i| i.offset());
            st.pc = next;
            let (cmd, run) = match command {
                Command::If(c) => (&**c, st.cmp),
                c => (c, true),
            };
            if run {
                if let Flow::Stop = self.exec(cmd, &mut st, &mut out, ch, next)? {
                    break;
                }
            }
        }
        if let Some(k) = st.tie.take() {
            out.push(st.tick, 0, &[0x80 | ch, k, 0]);
        }
        self.tracks.insert(no, out);
        Ok(())
    }

    fn exec(
        &mut self,
        cmd: &Command,
        st: &mut TrackState,
        out: &mut TrackOut,
        ch: u8,
        next: u32,
    ) -> Result<Flow> {
        let cc = |out: &mut TrackOut, tick: u64, n: u8, v: i32| {
            out.push(tick, 1, &[0xb0 | ch, n, clamp7(v)]);
        };
        let depth = st.calls.len() + st.loops.len();
        match cmd {
            Command::Note {
                key,
                velocity,
                length,
            } => {
                let len = self.value(*length).max(0) as u64;
                let k = clamp7(*key as i32 + st.transpose);
                let vel = (*velocity).clamp(1, 127);
                if st.tie_mode {
                    if let Some(old) = st.tie.take() {
                        out.push(st.tick, 0, &[0x80 | ch, old, 0]);
                    }
                    out.push(st.tick, 1, &[0x90 | ch, k, vel]);
                    st.tie = Some(k);
                } else {
                    out.push(st.tick, 1, &[0x90 | ch, k, vel]);
                    out.push(st.tick + len.max(1), 0, &[0x80 | ch, k, 0]);
                }
                if st.note_wait {
                    st.tick += len;
                }
            }
            Command::Wait(v) => st.tick += self.value(*v).max(0) as u64,
            Command::Program(v) => {
                let p = self.value(*v).max(0);
                if p > 127 {
                    cc(out, st.tick, 0, p >> 7);
                }
                out.push(st.tick, 1, &[0xc0 | ch, (p & 0x7f) as u8]);
            }
            Command::OpenTrack { track, offset } => self.pending.push((*track, *offset, st.tick)),
            Command::Jump(t) => {
                if let Some(&at) = st.first_seen.get(t) {
                    out.meta(at, 0x06, b"loop_start");
                    cc(out, at, 89, 0);
                    cc(out, st.tick, 90, 0);
                    out.meta(st.tick, 0x06, b"loop_end");
                    return Ok(Flow::Stop);
                }
                st.pc = *t;
            }
            Command::Call(t) => {
                if depth >= self.opts.max_depth {
                    return Ok(Flow::Stop);
                }
                st.calls.push(next);
                st.pc = *t;
            }
            Command::Return => match st.calls.pop() {
                Some(r) => st.pc = r,
                None => return Ok(Flow::Stop),
            },
            Command::Fin => return Ok(Flow::Stop),
            Command::AllocTrack(_) => {}
            Command::LoopEnd => {
                if let Some((start, count, done)) = st.loops.pop() {
                    if count == 0 {
                        cc(out, st.tick, 90, 0);
                        out.meta(st.tick, 0x06, b"loop_end");
                        return Ok(Flow::Stop);
                    }
                    if done + 1 < count {
                        st.loops.push((start, count, done + 1));
                        st.pc = start;
                    }
                }
            }
            Command::Var { op, var, value } => {
                let x = self.value(*value);
                let slot = *var as usize;
                if slot < 32 {
                    let cur = self.vars[slot];
                    let new = match op {
                        VarOp::Set => {
                            if slot < 4 && (0..=127).contains(&x) {
                                cc(out, st.tick, 16 + slot as u8, x);
                            }
                            x
                        }
                        VarOp::Add => cur.wrapping_add(x),
                        VarOp::Sub => cur.wrapping_sub(x),
                        VarOp::Mul => cur.wrapping_mul(x),
                        VarOp::Div if x != 0 => cur.wrapping_div(x),
                        VarOp::Div => cur,
                        VarOp::Shift if x >= 0 => cur.wrapping_shl(x as u32),
                        VarOp::Shift => cur.wrapping_shr(x.unsigned_abs()),
                        VarOp::Rand => x / 2,
                        cmp => {
                            st.cmp = match cmp {
                                VarOp::CmpEq => cur == x,
                                VarOp::CmpGe => cur >= x,
                                VarOp::CmpGt => cur > x,
                                VarOp::CmpLe => cur <= x,
                                VarOp::CmpLt => cur < x,
                                _ => cur != x,
                            };
                            cur
                        }
                    };
                    self.vars[slot] = new.clamp(-32768, 32767);
                }
            }
            Command::Param { op, value } => {
                let x = self.value(*value);
                let t = st.tick;
                match op {
                    ParamOp::Tempo => {
                        if x > 0 {
                            let us = 60_000_000u32 / x as u32;
                            self.conductor.meta(t, 0x51, &us.to_be_bytes()[1..]);
                        }
                    }
                    ParamOp::Pan => cc(out, t, 10, x),
                    ParamOp::Volume => cc(out, t, 7, x),
                    ParamOp::Volume2 => cc(out, t, 11, x),
                    ParamOp::MainVolume => cc(out, t, 12, x),
                    ParamOp::Transpose => st.transpose = x,
                    ParamOp::PitchBend => {
                        let b = (8192 + 64 * x.clamp(-128, 127)).clamp(0, 16383) as u16;
                        out.push(t, 1, &[0xe0 | ch, (b & 0x7f) as u8, (b >> 7) as u8]);
                    }
                    ParamOp::BendRange => {
                        cc(out, t, 101, 0);
                        cc(out, t, 100, 0);
                        cc(out, t, 6, x);
                    }
                    ParamOp::Priority => cc(out, t, 14, x),
                    ParamOp::NoteWait => st.note_wait = x != 0,
                    ParamOp::Tie => {
                        st.tie_mode = x != 0;
                        if !st.tie_mode {
                            if let Some(k) = st.tie.take() {
                                out.push(t, 0, &[0x80 | ch, k, 0]);
                            }
                        }
                    }
                    ParamOp::Porta => cc(out, t, 84, x),
                    ParamOp::ModDepth => cc(out, t, 1, x),
                    ParamOp::ModSpeed => cc(out, t, 21, x),
                    ParamOp::ModType => cc(out, t, 22, x),
                    ParamOp::ModRange => cc(out, t, 23, x),
                    ParamOp::PortaSwitch => cc(out, t, 65, if x != 0 { 127 } else { 0 }),
                    ParamOp::PortaTime => cc(out, t, 5, x),
                    ParamOp::Attack | ParamOp::Decay | ParamOp::Sustain | ParamOp::Release => {
                        if (0..=127).contains(&x) {
                            cc(out, t, 85 + (op.opcode() - ParamOp::Attack.opcode()), x);
                        }
                    }
                    ParamOp::LoopStart => {
                        if depth >= self.opts.max_depth {
                            return Ok(Flow::Stop);
                        }
                        let count = x.clamp(0, 255) as u8;
                        if count == 0 {
                            out.meta(t, 0x06, b"loop_start");
                            cc(out, t, 89, 0);
                        }
                        st.loops.push((next, count, 0));
                    }
                    ParamOp::ModDelay if x > 127 => cc(out, t, 27, x / 10),
                    ParamOp::ModDelay => cc(out, t, 26, x),
                    ParamOp::SweepPitch => cc(out, t, 28, x + 64),
                    ParamOp::PrintVar | ParamOp::Mute => {}
                }
            }
            Command::If(_) => return Err(SndError::Malformed("nested _if".into())),
        }
        Ok(Flow::Continue)
    }
}

/// Export the sequence whose track 0 starts at `start` in `data`.
pub fn seq_to_smf(data: &SeqData, start: u32, opts: &ExportOptions) -> Result<Vec<u8>> {
    let mut m = Machine {
        data,
        opts: *opts,
        vars: [-1; 32],
        conductor: TrackOut::default(),
        tracks: HashMap::new(),
        pending: Vec::new(),
    };
    m.run_track(0, start, 0)?;
    // Opened tracks run after the track that opened them, in opening order.
    let mut runs = 0;
    while !m.pending.is_empty() && runs < 64 {
        let (no, off, tick) = m.pending.remove(0);
        m.run_track(no, off, tick)?;
        runs += 1;
    }
    let mut nos: Vec<u8> = m.tracks.keys().copied().collect();
    nos.sort();
    let mut out = b"MThd".to_vec();
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&(1 + nos.len() as u16).to_be_bytes());
    out.extend_from_slice(&TIMEBASE.to_be_bytes());
    let mut conductor = std::mem::take(&mut m.conductor);
    conductor.meta(0, 0x03, b"Conductor");
    if !conductor.has_meta(0x51) {
        // Default tempo 120 (Sequence Data Manual table 7-1).
        conductor.meta(0, 0x51, &500_000u32.to_be_bytes()[1..]);
    }
    out.extend_from_slice(&conductor.chunk());
    for no in nos {
        out.extend_from_slice(&m.tracks.remove(&no).unwrap().chunk());
    }
    Ok(out)
}
