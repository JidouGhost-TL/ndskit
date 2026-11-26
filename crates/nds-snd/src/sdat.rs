//! SDAT: the NITRO-Composer sound archive.
//!
//! Structures from `nnsys/snd/sndarc.h`: `NNSSndArcHeader` (the NITRO file header, then
//! offset/size pairs for the symbol, info, FAT and file-image blocks), the block
//! structures `NNSSndArcSymbol`, `NNSSndArcInfo` and `NNSSndArcFat` (eight section
//! offsets, relative to the block start, for sequences, sequence archives, banks, wave
//! archives, players, groups, stream players and streams), the offset tables
//! `NNSSndArcOffsetTable` / `NNSSndArcSeqArcOffsetTable`, and the info records
//! `NNSSndArc{Seq,SeqArc,Bank,WaveArc,Player,Group,StrmPlayer,Strm}Info`.
//! Section meanings are from the NITRO-Composer Sound Archive Manual (§2.2).
//!
//! The SDK headers give the structures but not how the converter places them. The
//! layout written here was derived from, and is checked against, the corpus:
//!
//! * header: the 16-byte file header, the eight offset/size words, then reserved bytes
//!   up to `headerSize` (0x40); blocks follow contiguously (SYMB is absent when the
//!   archive was built without symbols);
//! * SYMB / INFO: the eight section offsets and 24 reserved bytes, then each section's
//!   table in section order; INFO puts each table's records right after it, SYMB puts
//!   every sequence archive's per-sequence name table right after the archive table and
//!   all name strings (NUL-terminated, in section order, each sequence archive's name
//!   followed by its sequence names) after the last table. Absent entries are offset 0.
//!   The header's symbol size is the unpadded end of the strings, the block itself is
//!   padded to 4 bytes;
//! * FAT: `count` then 16-byte `NNSSndArcFileInfo` records (`mem` and `reserved` kept);
//! * FILE: `kind`, `size`, `count`, then every file image in FAT order, each starting on
//!   a 32-byte boundary of the archive (some archives are packed on 4 bytes instead),
//!   zero-padded, the block ending on a boundary ([`FileLayout::Aligned`]). Anything
//!   else is kept verbatim ([`FileLayout::Explicit`]); none of the corpus needs it.
//!
//! [`Sdat::to_bytes`] rebuilds that layout from the model, so a parse/write cycle is
//! byte-identical and replacing files repacks with the same alignment rules. Wave
//! archives and streams (SWAR, STRM) are carried as opaque file images.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::error::{
    align_up, count_at, put_u16, put_u32, set_u32, slice, to_u32, u16_at, u32_at, u8_at, Result,
    SndError,
};
use crate::ssar::SeqParam;
use nds_nitro::{NitroFile, Signature, BLOCK_HEADER_SIZE, FILE_HEADER_SIZE};
use serde_json::json;

/// `NNS_SND_ARC_INVALID_WAVEARC_NO`.
pub const INVALID_WAVEARC_NO: u16 = 0xffff;
/// Alignment of file images in the FILE block.
pub const FILE_ALIGN: usize = 32;
/// Size of `NNSSndArcHeader`.
const ARC_HEADER_SIZE: usize = FILE_HEADER_SIZE + 32;
/// Section offset words plus reserved bytes at the start of SYMB and INFO payloads.
const SECTION_HEADER: usize = 8 * 4 + 24;

/// The eight sections, in on-disk order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Seq,
    SeqArc,
    Bank,
    WaveArc,
    Player,
    Group,
    StrmPlayer,
    Strm,
}

impl Section {
    pub const ALL: [Section; 8] = [
        Section::Seq,
        Section::SeqArc,
        Section::Bank,
        Section::WaveArc,
        Section::Player,
        Section::Group,
        Section::StrmPlayer,
        Section::Strm,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Section::Seq => "seq",
            Section::SeqArc => "seqarc",
            Section::Bank => "bank",
            Section::WaveArc => "wavearc",
            Section::Player => "player",
            Section::Group => "group",
            Section::StrmPlayer => "strmplayer",
            Section::Strm => "strm",
        }
    }

    /// Extension of the files this section's records point at.
    pub fn file_extension(self) -> Option<&'static str> {
        match self {
            Section::Seq => Some("sseq"),
            Section::SeqArc => Some("ssar"),
            Section::Bank => Some("sbnk"),
            Section::WaveArc => Some("swar"),
            Section::Strm => Some("strm"),
            _ => None,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

// ---------------------------------------------------------------------------------
// SYMB

/// A sequence archive's symbol and its per-sequence symbols.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SeqArcSymbols {
    pub name: Option<String>,
    /// `None` when the archive has no per-sequence table (offset 0).
    pub sequences: Option<Vec<Option<String>>>,
}

/// The symbol block: names per section, indexed like the info records.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Symbols {
    /// All sections except [`Section::SeqArc`]; `None` = section offset 0.
    pub names: [Option<Vec<Option<String>>>; 8],
    /// [`Section::SeqArc`].
    pub seq_arcs: Option<Vec<SeqArcSymbols>>,
    /// The 24 reserved bytes after the section offsets.
    pub reserved: [u8; 24],
}

impl Symbols {
    /// Name of entry `index` of `section`.
    pub fn name(&self, section: Section, index: usize) -> Option<&str> {
        if section == Section::SeqArc {
            return self.seq_arcs.as_ref()?.get(index)?.name.as_deref();
        }
        self.names[section.index()].as_ref()?.get(index)?.as_deref()
    }

    /// Names of `section` (sequence archive names for [`Section::SeqArc`]).
    pub fn section_names(&self, section: Section) -> Vec<Option<String>> {
        if section == Section::SeqArc {
            return self
                .seq_arcs
                .iter()
                .flatten()
                .map(|a| a.name.clone())
                .collect();
        }
        self.names[section.index()].clone().unwrap_or_default()
    }

    fn parse(block: &[u8]) -> Result<Self> {
        let p = BLOCK_HEADER_SIZE;
        let mut reserved = [0u8; 24];
        reserved.copy_from_slice(slice(block, p + 32, 24, "SYMB reserved")?);
        let string = |off: u32| -> Result<Option<String>> {
            if off == 0 {
                return Ok(None);
            }
            let s = block.get(off as usize..).ok_or(SndError::InvalidField {
                what: "symbol offset",
                offset: off as usize,
                value: off.into(),
            })?;
            let end = s
                .iter()
                .position(|&c| c == 0)
                .ok_or(SndError::Malformed(format!(
                    "symbol at {off:#x} is not NUL-terminated"
                )))?;
            Ok(Some(String::from_utf8_lossy(&s[..end]).into_owned()))
        };
        let table = |off: usize| -> Result<Vec<Option<String>>> {
            let n = count_at(block, off, "symbol table count")? as usize;
            (0..n)
                .map(|i| string(u32_at(block, off + 4 + i * 4, "symbol table")?))
                .collect()
        };
        let mut names: [Option<Vec<Option<String>>>; 8] = Default::default();
        let mut seq_arcs = None;
        for s in Section::ALL {
            let off = u32_at(block, p + s.index() * 4, "SYMB section offset")? as usize;
            if off == 0 {
                continue;
            }
            if s == Section::SeqArc {
                let n = count_at(block, off, "seqarc symbol count")? as usize;
                let mut v = Vec::with_capacity(n);
                for i in 0..n {
                    let sym = u32_at(block, off + 4 + i * 8, "seqarc symbol")?;
                    let tab = u32_at(block, off + 8 + i * 8, "seqarc symbol table")?;
                    v.push(SeqArcSymbols {
                        name: string(sym)?,
                        sequences: if tab == 0 {
                            None
                        } else {
                            Some(table(tab as usize)?)
                        },
                    });
                }
                seq_arcs = Some(v);
            } else {
                names[s.index()] = Some(table(off)?);
            }
        }
        Ok(Self {
            names,
            seq_arcs,
            reserved,
        })
    }

    /// Block bytes (header included) and the unpadded size.
    fn build(&self) -> Result<(Vec<u8>, usize)> {
        let mut b = vec![0u8; BLOCK_HEADER_SIZE + SECTION_HEADER];
        b[0..4].copy_from_slice(b"SYMB");
        b[BLOCK_HEADER_SIZE + 32..BLOCK_HEADER_SIZE + 56].copy_from_slice(&self.reserved);
        // String slots to patch, in string order: (slot position, string).
        let mut slots: Vec<(usize, &str)> = Vec::new();
        fn put_table<'s>(
            b: &mut Vec<u8>,
            names: &'s [Option<String>],
            slots: &mut Vec<(usize, &'s str)>,
        ) {
            put_u32(b, names.len() as u32);
            for n in names {
                if let Some(n) = n {
                    slots.push((b.len(), n.as_str()));
                }
                put_u32(b, 0);
            }
        }
        for s in Section::ALL {
            let here = to_u32(b.len(), "SYMB size")?;
            if s == Section::SeqArc {
                let Some(arcs) = &self.seq_arcs else { continue };
                set_u32(&mut b, BLOCK_HEADER_SIZE + s.index() * 4, here);
                put_u32(&mut b, arcs.len() as u32);
                let mut arc_slots = Vec::new();
                for _ in arcs {
                    arc_slots.push(b.len());
                    b.resize(b.len() + 8, 0);
                }
                // Strings go archive by archive: its name, then its sequence names.
                for (a, slot) in arcs.iter().zip(arc_slots) {
                    if let Some(n) = &a.name {
                        slots.push((slot, n.as_str()));
                    }
                    if let Some(seqs) = &a.sequences {
                        let at = to_u32(b.len(), "SYMB size")?;
                        set_u32(&mut b, slot + 4, at);
                        put_table(&mut b, seqs, &mut slots);
                    }
                }
            } else if let Some(names) = &self.names[s.index()] {
                set_u32(&mut b, BLOCK_HEADER_SIZE + s.index() * 4, here);
                put_table(&mut b, names, &mut slots);
            }
        }
        for (slot, s) in slots {
            let at = to_u32(b.len(), "SYMB size")?;
            set_u32(&mut b, slot, at);
            b.extend_from_slice(s.as_bytes());
            b.push(0);
        }
        let unpadded = b.len();
        b.resize(align_up(unpadded, 4), 0);
        let size = to_u32(b.len(), "SYMB size")?;
        set_u32(&mut b, 4, size);
        Ok((b, unpadded))
    }
}

// ---------------------------------------------------------------------------------
// INFO

/// `NNSSndArcSeqInfo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeqInfo {
    pub file_id: u32,
    pub param: SeqParam,
}

/// `NNSSndArcBankInfo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BankInfo {
    pub file_id: u32,
    /// Wave archive numbers per bank slot; `0xFFFF` = unused.
    pub wave_arc_no: [u16; 4],
}

/// `NNSSndArcWaveArcInfo` (`fileId:24`, `flags:8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaveArcInfo {
    pub file_id: u32,
    /// Bit 0: `NNS_SND_ARC_WAVEARC_SINGLE_LOAD`.
    pub flags: u8,
}

/// `NNSSndArcPlayerInfo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerInfo {
    pub seq_max: u8,
    pub padding: u8,
    pub alloc_ch_bit_flag: u16,
    pub heap_size: u32,
}

/// `NNSSndArcGroupItem`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupItem {
    /// `NNSSndArcSndType`: 0 seq, 1 bank, 2 wave archive, 3 sequence archive.
    pub kind: u8,
    /// `NNS_SND_ARC_LOAD_*` bits.
    pub load_flag: u8,
    pub padding: u16,
    pub index: u32,
}

/// `NNSSndArcStrmPlayerInfo`. The header declares `chNoList[2]`; archives hold a
/// 24-byte record whose remaining bytes are kept verbatim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrmPlayerInfo {
    pub num_channels: u8,
    /// `chNoList` and the bytes after it.
    pub ch_no_list: [u8; 23],
}

/// `NNSSndArcStrmInfo` plus the 4 bytes that follow it in archives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrmInfo {
    pub file_id: u32,
    pub volume: u8,
    pub player_prio: u8,
    pub player_no: u8,
    /// Bit 0: `NNS_SND_ARC_STRM_FORCE_STEREO`.
    pub flags: u8,
    pub reserved: u32,
}

/// The info block: one record list per section; `None` entries are offset 0.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Info {
    pub seqs: Vec<Option<SeqInfo>>,
    pub seq_arcs: Vec<Option<u32>>,
    pub banks: Vec<Option<BankInfo>>,
    pub wave_arcs: Vec<Option<WaveArcInfo>>,
    pub players: Vec<Option<PlayerInfo>>,
    pub groups: Vec<Option<Vec<GroupItem>>>,
    pub strm_players: Vec<Option<StrmPlayerInfo>>,
    pub strms: Vec<Option<StrmInfo>>,
    pub reserved: [u8; 24],
}

impl Info {
    fn parse(block: &[u8]) -> Result<Self> {
        let p = BLOCK_HEADER_SIZE;
        let mut info = Info::default();
        info.reserved
            .copy_from_slice(slice(block, p + 32, 24, "INFO reserved")?);
        for s in Section::ALL {
            let off = u32_at(block, p + s.index() * 4, "INFO section offset")? as usize;
            if off == 0 {
                return Err(SndError::Malformed(format!(
                    "INFO section {} missing",
                    s.name()
                )));
            }
            let n = count_at(block, off, "INFO table count")? as usize;
            for i in 0..n {
                let r = u32_at(block, off + 4 + i * 4, "INFO table")? as usize;
                macro_rules! rec {
                    ($list:ident, $e:expr) => {
                        info.$list.push(if r == 0 { None } else { Some($e) })
                    };
                }
                match s {
                    Section::Seq => rec!(
                        seqs,
                        SeqInfo {
                            file_id: u32_at(block, r, "seq info")?,
                            param: SeqParam::parse(block, r + 4)?,
                        }
                    ),
                    Section::SeqArc => rec!(seq_arcs, u32_at(block, r, "seqarc info")?),
                    Section::Bank => rec!(
                        banks,
                        BankInfo {
                            file_id: u32_at(block, r, "bank info")?,
                            wave_arc_no: [
                                u16_at(block, r + 4, "bank info")?,
                                u16_at(block, r + 6, "bank info")?,
                                u16_at(block, r + 8, "bank info")?,
                                u16_at(block, r + 10, "bank info")?,
                            ],
                        }
                    ),
                    Section::WaveArc => {
                        rec!(wave_arcs, {
                            let w = u32_at(block, r, "wavearc info")?;
                            WaveArcInfo {
                                file_id: w & 0xff_ffff,
                                flags: (w >> 24) as u8,
                            }
                        })
                    }
                    Section::Player => rec!(
                        players,
                        PlayerInfo {
                            seq_max: u8_at(block, r, "player info")?,
                            padding: u8_at(block, r + 1, "player info")?,
                            alloc_ch_bit_flag: u16_at(block, r + 2, "player info")?,
                            heap_size: u32_at(block, r + 4, "player info")?,
                        }
                    ),
                    Section::Group => rec!(groups, {
                        let c = count_at(block, r, "group count")? as usize;
                        (0..c)
                            .map(|k| {
                                let o = r + 4 + k * 8;
                                Ok(GroupItem {
                                    kind: u8_at(block, o, "group item")?,
                                    load_flag: u8_at(block, o + 1, "group item")?,
                                    padding: u16_at(block, o + 2, "group item")?,
                                    index: u32_at(block, o + 4, "group item")?,
                                })
                            })
                            .collect::<Result<Vec<_>>>()?
                    }),
                    Section::StrmPlayer => rec!(strm_players, {
                        let s = slice(block, r, 24, "strm player info")?;
                        let mut ch_no_list = [0u8; 23];
                        ch_no_list.copy_from_slice(&s[1..]);
                        StrmPlayerInfo {
                            num_channels: s[0],
                            ch_no_list,
                        }
                    }),
                    Section::Strm => rec!(strms, {
                        let s = slice(block, r, 12, "strm info")?;
                        StrmInfo {
                            file_id: u32_at(s, 0, "strm info")?,
                            volume: s[4],
                            player_prio: s[5],
                            player_no: s[6],
                            flags: s[7],
                            reserved: u32_at(s, 8, "strm info")?,
                        }
                    }),
                }
            }
        }
        Ok(info)
    }

    fn len(&self, s: Section) -> usize {
        match s {
            Section::Seq => self.seqs.len(),
            Section::SeqArc => self.seq_arcs.len(),
            Section::Bank => self.banks.len(),
            Section::WaveArc => self.wave_arcs.len(),
            Section::Player => self.players.len(),
            Section::Group => self.groups.len(),
            Section::StrmPlayer => self.strm_players.len(),
            Section::Strm => self.strms.len(),
        }
    }

    /// Encoded record `i` of `s`, or `None` when absent.
    fn record(&self, s: Section, i: usize) -> Option<Vec<u8>> {
        let mut o = Vec::new();
        match s {
            Section::Seq => {
                let r = self.seqs[i]?;
                put_u32(&mut o, r.file_id);
                r.param.write(&mut o);
            }
            Section::SeqArc => put_u32(&mut o, self.seq_arcs[i]?),
            Section::Bank => {
                let r = self.banks[i]?;
                put_u32(&mut o, r.file_id);
                r.wave_arc_no.iter().for_each(|&w| put_u16(&mut o, w));
            }
            Section::WaveArc => {
                let r = self.wave_arcs[i]?;
                put_u32(&mut o, (r.file_id & 0xff_ffff) | (r.flags as u32) << 24);
            }
            Section::Player => {
                let r = self.players[i]?;
                o.extend_from_slice(&[r.seq_max, r.padding]);
                put_u16(&mut o, r.alloc_ch_bit_flag);
                put_u32(&mut o, r.heap_size);
            }
            Section::Group => {
                let r = self.groups[i].as_ref()?;
                put_u32(&mut o, r.len() as u32);
                for it in r {
                    o.extend_from_slice(&[it.kind, it.load_flag]);
                    put_u16(&mut o, it.padding);
                    put_u32(&mut o, it.index);
                }
            }
            Section::StrmPlayer => {
                let r = self.strm_players[i]?;
                o.push(r.num_channels);
                o.extend_from_slice(&r.ch_no_list);
            }
            Section::Strm => {
                let r = self.strms[i]?;
                put_u32(&mut o, r.file_id);
                o.extend_from_slice(&[r.volume, r.player_prio, r.player_no, r.flags]);
                put_u32(&mut o, r.reserved);
            }
        }
        Some(o)
    }

    fn build(&self) -> Result<Vec<u8>> {
        let mut b = vec![0u8; BLOCK_HEADER_SIZE + SECTION_HEADER];
        b[0..4].copy_from_slice(b"INFO");
        b[BLOCK_HEADER_SIZE + 32..BLOCK_HEADER_SIZE + 56].copy_from_slice(&self.reserved);
        for s in Section::ALL {
            let here = to_u32(b.len(), "INFO size")?;
            set_u32(&mut b, BLOCK_HEADER_SIZE + s.index() * 4, here);
            let n = self.len(s);
            let table = b.len();
            put_u32(&mut b, n as u32);
            b.resize(table + 4 + n * 4, 0);
            for i in 0..n {
                if let Some(rec) = self.record(s, i) {
                    let at = to_u32(b.len(), "INFO size")?;
                    set_u32(&mut b, table + 4 + i * 4, at);
                    b.extend_from_slice(&rec);
                }
            }
        }
        b.resize(align_up(b.len(), 4), 0);
        let size = to_u32(b.len(), "INFO size")?;
        set_u32(&mut b, 4, size);
        Ok(b)
    }

    /// File id referenced by record `i` of `s`.
    pub fn file_id(&self, s: Section, i: usize) -> Option<u32> {
        match s {
            Section::Seq => self.seqs.get(i)?.map(|r| r.file_id),
            Section::SeqArc => *self.seq_arcs.get(i)?,
            Section::Bank => self.banks.get(i)?.map(|r| r.file_id),
            Section::WaveArc => self.wave_arcs.get(i)?.map(|r| r.file_id),
            Section::Strm => self.strms.get(i)?.map(|r| r.file_id),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------
// Archive

/// FILE block header: `kind`, `size`, `count`.
const FILE_BLOCK_HEADER: usize = BLOCK_HEADER_SIZE + 4;

/// Image offsets (archive-absolute) and block end for an aligned layout.
fn aligned_positions(
    file_off: usize,
    sizes: impl Iterator<Item = usize>,
    a: usize,
) -> (Vec<usize>, usize) {
    let mut pos = file_off + FILE_BLOCK_HEADER;
    let mut v = Vec::new();
    for s in sizes {
        pos = align_up(pos, a);
        v.push(pos);
        pos += s;
    }
    (v, align_up(pos, a))
}

/// One FAT entry and its file image.
#[derive(Debug, Clone)]
pub struct SdatFile {
    pub data: Vec<u8>,
    /// `NNSSndArcFileInfo::offset` as parsed: where the image starts, from the start of
    /// the archive (its `size` is `data.len()`). Informational: [`Sdat::to_bytes`]
    /// recomputes the offsets from the [`FileLayout`]; 0 for images built in memory.
    pub offset: u32,
    /// `NNSSndArcFileInfo::mem` as stored (a runtime pointer; normally 0).
    pub mem: u32,
    pub reserved: u32,
}

/// Equal when the images and the stored `mem`/`reserved` words are; the parsed
/// [`SdatFile::offset`] is informational and not compared.
impl PartialEq for SdatFile {
    fn eq(&self, other: &Self) -> bool {
        self.data == other.data && self.mem == other.mem && self.reserved == other.reserved
    }
}

impl Eq for SdatFile {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sdat {
    pub version: u16,
    /// Bytes from the end of `NNSSndArcHeader` to `headerSize`.
    pub header_reserved: Vec<u8>,
    pub symbols: Option<Symbols>,
    /// The SYMB block kept verbatim (header included) with the archive header's stored
    /// SYMB size word, when its tables do not resolve to strings inside the block. One
    /// retail archive has the block overwritten from its 96th sequence entry on; the
    /// runtime never reads symbols, so the archive still plays. `symbols` is then `None`.
    pub symbols_raw: Option<(Vec<u8>, u32)>,
    pub info: Info,
    pub files: Vec<SdatFile>,
    /// How file images are placed in the FILE block.
    pub file_layout: FileLayout,
    /// Bytes after the archive's `fileSize` (padding added by the ROM filesystem).
    pub trailing: Vec<u8>,
}

/// Placement of file images in the FILE block (after its `kind`, `size` and `count`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileLayout {
    /// Each image starts at the first multiple of `n` (archive offset) at or after the
    /// end of the previous one, zero-padded; the block ends on a multiple of `n`. The
    /// converter uses 32 ([`FILE_ALIGN`]); some archives are packed (4).
    Aligned(u32),
    /// Anything else (non-zero padding, overlapping or out-of-order images): the block
    /// payload after `count`, kept verbatim with each image's offset in it. File
    /// images must keep their size; switch to [`FileLayout::Aligned`] to repack.
    Explicit { offsets: Vec<u32>, payload: Vec<u8> },
}

/// An entry of [`Sdat::entries`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub section: Section,
    pub index: usize,
    pub name: Option<String>,
    pub file_id: Option<u32>,
}

impl Entry {
    /// `NAME` or `<section>_<index>` when unnamed.
    pub fn display_name(&self) -> String {
        self.name
            .clone()
            .unwrap_or_else(|| format!("{}_{:04}", self.section.name(), self.index))
    }
}

impl Sdat {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let file = NitroFile::parse_expecting(bytes, b"SDAT")?;
        let hs = file.header.header_size as usize;
        if hs < ARC_HEADER_SIZE {
            return Err(SndError::InvalidField {
                what: "SDAT headerSize",
                offset: 12,
                value: hs as u64,
            });
        }
        let b = file.bytes;
        let word = |i: usize| u32_at(b, FILE_HEADER_SIZE + i * 4, "SDAT header");
        let find = |kind: &[u8; 4], idx: usize| -> Result<Option<&[u8]>> {
            let off = word(idx * 2)? as usize;
            if off == 0 {
                return Ok(None);
            }
            let blk =
                file.blocks
                    .iter()
                    .find(|k| k.offset == off)
                    .ok_or(SndError::InvalidField {
                        what: "SDAT block offset",
                        offset: FILE_HEADER_SIZE + idx * 8,
                        value: off as u64,
                    })?;
            if !blk.kind.is(kind) {
                return Err(SndError::Malformed(format!(
                    "SDAT block at {off:#x} is {:?}, expected {}",
                    blk.kind,
                    String::from_utf8_lossy(kind)
                )));
            }
            Ok(Some(&b[off..off + blk.size as usize]))
        };
        let symb = find(b"SYMB", 0)?;
        let info = find(b"INFO", 1)?.ok_or(SndError::Malformed("SDAT without INFO".into()))?;
        let fat = find(b"FAT ", 2)?.ok_or(SndError::Malformed("SDAT without FAT".into()))?;
        let fimg = find(b"FILE", 3)?.ok_or(SndError::Malformed("SDAT without FILE".into()))?;
        let fimg_off = word(6)? as usize;
        if file.blocks.len() != 3 + symb.is_some() as usize || !file.slack().is_empty() {
            return Err(SndError::Malformed("SDAT has unexpected blocks".into()));
        }

        let (symbols, symbols_raw) = match symb.map(Symbols::parse).transpose() {
            Ok(s) => (s, None),
            Err(_) => (None, symb.map(|blk| (blk.to_vec(), word(1).unwrap_or(0)))),
        };
        let info_m = Info::parse(info)?;
        let n = count_at(fat, BLOCK_HEADER_SIZE, "FAT count")? as usize;
        let fcount = u32_at(fimg, BLOCK_HEADER_SIZE, "FILE count")?;
        if fcount as usize != n {
            return Err(SndError::InvalidField {
                what: "FILE count differs from FAT count",
                offset: fimg_off + BLOCK_HEADER_SIZE,
                value: fcount.into(),
            });
        }
        let mut files = Vec::with_capacity(n);
        let mut rel_offsets = Vec::with_capacity(n);
        for i in 0..n {
            let o = BLOCK_HEADER_SIZE + 4 + i * 16;
            let off = u32_at(fat, o, "FAT entry")? as usize;
            let size = u32_at(fat, o + 4, "FAT entry")? as usize;
            let rel =
                off.checked_sub(fimg_off + FILE_BLOCK_HEADER)
                    .ok_or(SndError::InvalidField {
                        what: "FAT file offset inside the FILE block header",
                        offset: o,
                        value: off as u64,
                    })?;
            files.push(SdatFile {
                data: slice(fimg, FILE_BLOCK_HEADER + rel, size, "SDAT file image")?.to_vec(),
                offset: off as u32,
                mem: u32_at(fat, o + 8, "FAT entry")?,
                reserved: u32_at(fat, o + 12, "FAT entry")?,
            });
            rel_offsets.push(rel as u32);
        }
        let payload = &fimg[FILE_BLOCK_HEADER..];
        let layout = [32usize, 16, 8, 4, 1].into_iter().find(|&a| {
            let (pos, end) = aligned_positions(fimg_off, files.iter().map(|f| f.data.len()), a);
            if end != fimg_off + fimg.len()
                || pos
                    .iter()
                    .zip(&rel_offsets)
                    .any(|(&p, &r)| p != fimg_off + FILE_BLOCK_HEADER + r as usize)
            {
                return false;
            }
            // Padding must be zero: everything outside the images.
            let mut covered = fimg_off + FILE_BLOCK_HEADER;
            for (p, f) in pos.iter().zip(&files) {
                if b[covered..*p].iter().any(|&c| c != 0) {
                    return false;
                }
                covered = p + f.data.len();
            }
            b[covered..end].iter().all(|&c| c == 0)
        });
        let file_layout = match layout {
            Some(a) => FileLayout::Aligned(a as u32),
            None => FileLayout::Explicit {
                offsets: rel_offsets,
                payload: payload.to_vec(),
            },
        };
        Ok(Self {
            version: file.header.version,
            header_reserved: b[ARC_HEADER_SIZE..hs].to_vec(),
            symbols,
            symbols_raw,
            info: info_m,
            files,
            file_layout,
            trailing: file.trailing.to_vec(),
        })
    }

    /// Write the archive with the converter's layout (see the module docs).
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let hs = ARC_HEADER_SIZE + self.header_reserved.len();
        let mut out = vec![0u8; hs];
        out[ARC_HEADER_SIZE..].copy_from_slice(&self.header_reserved);
        let mut words = [0u32; 8];
        let mut blocks = 0u16;
        if let Some(sym) = &self.symbols {
            let (blk, unpadded) = sym.build()?;
            words[0] = to_u32(out.len(), "SDAT size")?;
            words[1] = to_u32(unpadded, "SDAT size")?;
            out.extend_from_slice(&blk);
            blocks += 1;
        } else if let Some((blk, size)) = &self.symbols_raw {
            words[0] = to_u32(out.len(), "SDAT size")?;
            words[1] = *size;
            out.extend_from_slice(blk);
            blocks += 1;
        }
        let info = self.info.build()?;
        words[2] = to_u32(out.len(), "SDAT size")?;
        words[3] = to_u32(info.len(), "SDAT size")?;
        out.extend_from_slice(&info);
        // FAT: sizes are known; offsets follow from the FILE layout.
        let fat_off = out.len();
        let fat_len = BLOCK_HEADER_SIZE + 4 + self.files.len() * 16;
        let file_off = fat_off + fat_len;
        let (positions, file_end) = match &self.file_layout {
            FileLayout::Aligned(a) => {
                if !a.is_power_of_two() {
                    return Err(SndError::Malformed(format!(
                        "file alignment {a} is not a power of two"
                    )));
                }
                aligned_positions(
                    file_off,
                    self.files.iter().map(|f| f.data.len()),
                    *a as usize,
                )
            }
            FileLayout::Explicit { offsets, payload } => {
                if offsets.len() != self.files.len() {
                    return Err(SndError::Malformed(
                        "explicit layout offset count differs from files".into(),
                    ));
                }
                let mut v = Vec::with_capacity(offsets.len());
                for (o, f) in offsets.iter().zip(&self.files) {
                    if *o as usize + f.data.len() > payload.len() {
                        return Err(SndError::Malformed(
                            "file grew past its explicit slot; switch to FileLayout::Aligned"
                                .into(),
                        ));
                    }
                    v.push(file_off + FILE_BLOCK_HEADER + *o as usize);
                }
                (v, file_off + FILE_BLOCK_HEADER + payload.len())
            }
        };
        let mut fat = Vec::with_capacity(fat_len);
        fat.extend_from_slice(b"FAT ");
        put_u32(&mut fat, to_u32(fat_len, "SDAT size")?);
        put_u32(&mut fat, self.files.len() as u32);
        for (f, p) in self.files.iter().zip(&positions) {
            put_u32(&mut fat, to_u32(*p, "SDAT size")?);
            put_u32(&mut fat, to_u32(f.data.len(), "SDAT size")?);
            put_u32(&mut fat, f.mem);
            put_u32(&mut fat, f.reserved);
        }
        words[4] = to_u32(fat_off, "SDAT size")?;
        words[5] = to_u32(fat_len, "SDAT size")?;
        out.extend_from_slice(&fat);
        let file_len = file_end - file_off;
        words[6] = to_u32(file_off, "SDAT size")?;
        words[7] = to_u32(file_len, "SDAT size")?;
        out.extend_from_slice(b"FILE");
        put_u32(&mut out, to_u32(file_len, "SDAT size")?);
        put_u32(&mut out, self.files.len() as u32);
        if let FileLayout::Explicit { payload, .. } = &self.file_layout {
            out.extend_from_slice(payload);
        }
        out.resize(file_end, 0);
        for (f, p) in self.files.iter().zip(&positions) {
            out[*p..*p + f.data.len()].copy_from_slice(&f.data);
        }
        blocks += 3;
        let header = nds_nitro::FileHeader {
            signature: Signature(*b"SDAT"),
            byte_order: nds_nitro::BYTE_ORDER_LITTLE,
            version: self.version,
            file_size: to_u32(out.len(), "SDAT size")?,
            header_size: hs as u16,
            data_blocks: blocks,
        };
        out[..FILE_HEADER_SIZE].copy_from_slice(&header.to_bytes());
        for (i, w) in words.iter().enumerate() {
            set_u32(&mut out, FILE_HEADER_SIZE + i * 4, *w);
        }
        out.extend_from_slice(&self.trailing);
        Ok(out)
    }

    /// Every record of every section with its name and file id.
    pub fn entries(&self) -> Vec<Entry> {
        let mut v = Vec::new();
        for s in Section::ALL {
            for index in 0..self.info.len(s) {
                v.push(Entry {
                    section: s,
                    index,
                    name: self
                        .symbols
                        .as_ref()
                        .and_then(|y| y.name(s, index))
                        .map(str::to_owned),
                    file_id: self.info.file_id(s, index),
                });
            }
        }
        v
    }

    /// Index of the record of `section` named `name`.
    pub fn lookup(&self, section: Section, name: &str) -> Option<usize> {
        let sym = self.symbols.as_ref()?;
        (0..self.info.len(section)).find(|&i| sym.name(section, i) == Some(name))
    }

    /// File image of record `index` of `section`.
    pub fn file_of(&self, section: Section, index: usize) -> Option<&[u8]> {
        let id = self.info.file_id(section, index)?;
        self.files.get(id as usize).map(|f| f.data.as_slice())
    }

    /// File image of the record of `section` named `name`.
    pub fn extract(&self, section: Section, name: &str) -> Option<&[u8]> {
        self.file_of(section, self.lookup(section, name)?)
    }

    /// Replace a file image; [`to_bytes`](Self::to_bytes) relocates everything after it.
    pub fn replace_file(&mut self, file_id: u32, data: Vec<u8>) -> Result<()> {
        let f = self
            .files
            .get_mut(file_id as usize)
            .ok_or(SndError::InvalidField {
                what: "file id",
                offset: 0,
                value: file_id.into(),
            })?;
        f.data = data;
        if matches!(self.file_layout, FileLayout::Explicit { .. }) {
            self.file_layout = FileLayout::Aligned(FILE_ALIGN as u32);
        }
        Ok(())
    }

    /// Per-sequence names of sequence archive `index`.
    pub fn seq_arc_names(&self, index: usize) -> Option<&[Option<String>]> {
        self.symbols
            .as_ref()?
            .seq_arcs
            .as_ref()?
            .get(index)?
            .sequences
            .as_deref()
    }

    /// Neutral JSON description of every section.
    pub fn to_json(&self) -> serde_json::Value {
        let name = |s: Section, i: usize| -> serde_json::Value {
            self.symbols
                .as_ref()
                .and_then(|y| y.name(s, i))
                .map_or(serde_json::Value::Null, |n| n.into())
        };
        let mut sections = serde_json::Map::new();
        let list = |s: Section, f: &dyn Fn(usize) -> Option<serde_json::Value>| {
            (0..self.info.len(s))
                .map(|i| match f(i) {
                    Some(mut v) => {
                        v["index"] = i.into();
                        v["name"] = name(s, i);
                        v
                    }
                    None => json!({ "index": i, "name": name(s, i), "absent": true }),
                })
                .collect::<Vec<_>>()
        };
        let i = &self.info;
        sections.insert(
            "seq".into(),
            json!(list(Section::Seq, &|k| i.seqs[k].map(|r| {
                let mut v = r.param.to_json();
                v["file_id"] = r.file_id.into();
                v
            }))),
        );
        sections.insert(
            "seqarc".into(),
            json!(list(Section::SeqArc, &|k| i.seq_arcs[k].map(|f| {
                let mut v = json!({ "file_id": f });
                if let Some(n) = self.seq_arc_names(k) {
                    v["sequences"] = json!(n);
                }
                v
            }))),
        );
        sections.insert("bank".into(), json!(list(Section::Bank, &|k| i.banks[k].map(|r| json!({
            "file_id": r.file_id,
            "wave_arcs": r.wave_arc_no.iter().map(|&w| if w == INVALID_WAVEARC_NO { serde_json::Value::Null } else { w.into() }).collect::<Vec<_>>(),
        })))));
        sections.insert(
            "wavearc".into(),
            json!(list(Section::WaveArc, &|k| i.wave_arcs[k].map(|r| json!({
                "file_id": r.file_id, "flags": r.flags,
            })))),
        );
        sections.insert(
            "player".into(),
            json!(list(Section::Player, &|k| {
                i.players[k].map(|r| json!({
            "seq_max": r.seq_max, "alloc_channels": r.alloc_ch_bit_flag, "heap_size": r.heap_size,
        }))
            })),
        );
        sections.insert(
            "group".into(),
            json!(list(Section::Group, &|k| i.groups[k].as_ref().map(
                |r| json!({
                    "items": r.iter().map(|it| json!({
                        "type": group_type(it.kind),
                        "load_flag": it.load_flag, "index": it.index,
                    })).collect::<Vec<_>>(),
                })
            ))),
        );
        sections.insert(
            "strmplayer".into(),
            json!(list(Section::StrmPlayer, &|k| i.strm_players[k].map(
                |r| json!({
                    "num_channels": r.num_channels,
                    "channels": r.ch_no_list[..(r.num_channels as usize).min(23)].to_vec(),
                })
            ))),
        );
        sections.insert(
            "strm".into(),
            json!(list(Section::Strm, &|k| i.strms[k].map(|r| json!({
                "file_id": r.file_id, "volume": r.volume, "player_prio": r.player_prio,
                "player": r.player_no, "flags": r.flags,
            })))),
        );
        json!({
            "format": "SDAT",
            "version": self.version,
            "file_count": self.files.len(),
            "has_symbols": self.symbols.is_some(),
            "sections": sections,
        })
    }
}

fn group_type(kind: u8) -> &'static str {
    ["seq", "bank", "wavearc", "seqarc"]
        .get(kind as usize)
        .copied()
        .unwrap_or("invalid")
}
