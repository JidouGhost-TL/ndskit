//! MessageEditor message resources (`.bmg`, signature `MESG`, type `bmg1`).
//!
//! # Sources
//! MessageEditor 4.3 (Nintendo), `DevDoc/index.chm` header listings and `Help/`:
//! - `JResource.h`: `FileHeader { u32 signature, dataType, dataSize, numBlocks }`,
//!   `BlockHeader { u32 kind, size }`, `ResourceBlockAlign = 32`.
//! - `MessageResource.h`: `MesgHeader` (FileHeader + `u8 charset, reserved0; u16
//!   reserved1; u32 reserved[2]; u32 userWork`), block kinds `INF1 MID1 DAT1 STR1 FLW1
//!   FLI1`, `MesgInfo { BlockHeader; u16 numEntries, entrySize, groupID; u8 defColorID,
//!   messageIDExp }`, `MesgID { BlockHeader; u16 numEntries; u8 format, info; u32
//!   reserve }`, `MesgFlow { BlockHeader; u16 numNodes, numBranchIndex; u32 reserved;
//!   nodes; u16 branchIndex[]; u8 branchGroup[] }`, `MesgLebelInfo { BlockHeader; u16
//!   numLabels; u8 nodeSize, reserved0; u32 reserved1 }` + `MesgLabelNode { u32 labelID;
//!   u16 nodeIndex, reserved }`, flow nodes `MesgFlowNodeMessage { u8 type,
//!   messageGroupID; u16 messageIndex, nextNodeIndex; u8 nextNodeGroupID, reserved }` and
//!   `MesgFlowNodeBranch { u8 type, numBranch; u16 nodeData, userParam, branchInfoIndex
//!   }`, node types (message 1, branch 2, event 3), `Charset` enum (one-byte 1, two-byte
//!   2, SJIS 3, UTF-8 4), `IDInfoType` (32_0 … 0_32), `MR_INVALID_ID 0xFFFF`, and an
//!   output byte-order switch (`bReverseEndian`). Message and string buffers start with
//!   one NUL (`init()` resizes both to `{'\0'}`).
//! - Help (`glossary`, `setoutput_*`, `attr_tag`): one resource per group; the INF1 entry
//!   holds the message plus the user-selected output items (attributes); string
//!   attributes go to STR1; message IDs to MID1 when numeric.
//!
//! Corpus-derived (9,004 unique resources from 15 titles, all little endian):
//! - `signature`/`dataType` are stored as the bytes `MESG` `bmg1`; numbers are
//!   little endian.
//! - Every INF1 entry starts with a u32 byte offset into the DAT1 body; the other
//!   `entrySize - 4` bytes are attributes, kept verbatim.
//! - Blocks and the file are padded with zero bytes to 32; the padding is kept.
//! - Files carrying FLW1 declare a `dataSize` that leaves out the FLW1 block, and some
//!   with FLW1 and FLI1 one that leaves out both; `dataSize` is kept as stored and
//!   checked against the three rules.
//! - A last FLI1 block may declare a size padded to the 32-byte block alignment while
//!   the file ends after its label table ([`Bmg::missing_tail`]).
//! - Two-byte (UTF-16) offsets are byte offsets.
//! - Some files declare one more block in `numBlocks` than they store: the data ends
//!   after the last stored block and `dataSize` equals the stored length
//!   ([`Bmg::undeclared_blocks`]). The block walker in our decompiles steps `numBlocks`
//!   times by each block's size and keeps pointers only to the kinds it knows, so it
//!   never needs the absent block.
use crate::encoding::TextEncoding;
use crate::message::{Codec, Message, TagStyle};
#[allow(unused_imports)]
use crate::prelude::*;
use formatkit_core::{Error, Result};

/// `ResourceBlockAlign`.
pub const BLOCK_ALIGN: usize = 32;
/// Upper bound on blocks per file, checked before allocating.
pub const MAX_BLOCKS: usize = 64;
const HEADER_SIZE: usize = 32;

/// `MessageResource::Charset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Charset {
    Undefined,
    OneByte,
    TwoByte,
    ShiftJis,
    Utf8,
    /// A value outside the enum, kept verbatim.
    Other(u8),
}

impl Charset {
    pub fn from_raw(v: u8) -> Self {
        match v {
            0 => Charset::Undefined,
            1 => Charset::OneByte,
            2 => Charset::TwoByte,
            3 => Charset::ShiftJis,
            4 => Charset::Utf8,
            o => Charset::Other(o),
        }
    }

    pub fn to_raw(self) -> u8 {
        match self {
            Charset::Undefined => 0,
            Charset::OneByte => 1,
            Charset::TwoByte => 2,
            Charset::ShiftJis => 3,
            Charset::Utf8 => 4,
            Charset::Other(o) => o,
        }
    }

    /// Text encoding for this charset. One-byte text is read as CP1252 (the one-byte
    /// letter order of the NITRO-System font converter). `None` for undefined values.
    pub fn encoding(self, big_endian: bool) -> Option<TextEncoding> {
        Some(match self {
            Charset::OneByte => TextEncoding::Cp1252,
            Charset::TwoByte if big_endian => TextEncoding::Utf16Be,
            Charset::TwoByte => TextEncoding::Utf16Le,
            Charset::ShiftJis => TextEncoding::ShiftJis,
            Charset::Utf8 => TextEncoding::Utf8,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Charset::Undefined => "undefined",
            Charset::OneByte => "one-byte",
            Charset::TwoByte => "two-byte",
            Charset::ShiftJis => "shift_jis",
            Charset::Utf8 => "utf-8",
            Charset::Other(_) => "other",
        }
    }
}

/// One INF1 entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoEntry {
    /// Byte offset of the message in the DAT1 body.
    pub offset: u32,
    /// The remaining `entrySize - 4` bytes (output attributes), verbatim.
    pub attributes: Vec<u8>,
}

/// `INF1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub entry_size: u16,
    pub group_id: u16,
    pub default_color: u8,
    pub message_id_exp: u8,
    pub entries: Vec<InfoEntry>,
    pub padding: Vec<u8>,
}

/// `MID1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageIds {
    pub format: u8,
    pub info: u8,
    pub reserved: u32,
    pub ids: Vec<u32>,
    pub padding: Vec<u8>,
}

/// One 8-byte flow node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlowNode {
    /// `MesgFlowNodeMessage` (type 1).
    Message {
        group: u8,
        message_index: u16,
        next_node: u16,
        next_group: u8,
        reserved: u8,
    },
    /// `MesgFlowNodeBranch` (type 2).
    Branch {
        num_branch: u8,
        node_data: u16,
        user_param: u16,
        branch_info_index: u16,
    },
    /// Event (type 3) and any other type: the 8 bytes verbatim.
    Other([u8; 8]),
}

/// `FLW1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flow {
    pub reserved: u32,
    pub nodes: Vec<FlowNode>,
    pub branch_index: Vec<u16>,
    pub branch_group: Vec<u8>,
    pub padding: Vec<u8>,
}

/// `MesgLabelNode`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelNode {
    pub label_id: u32,
    pub node_index: u16,
    pub reserved: u16,
}

/// `FLI1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowLabels {
    pub node_size: u8,
    pub reserved0: u8,
    pub reserved1: u32,
    pub labels: Vec<LabelNode>,
    /// Bytes of each node past the 8 typed ones when `node_size > 8`, then padding.
    pub extra: Vec<u8>,
}

/// A data block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Info(Info),
    /// `DAT1` body: the message pool (padding included).
    Data(Vec<u8>),
    /// `STR1` body: the string-attribute pool (padding included).
    Strings(Vec<u8>),
    Ids(MessageIds),
    Flow(Flow),
    Labels(FlowLabels),
    /// Any other block kind, body verbatim.
    Unknown {
        kind: [u8; 4],
        body: Vec<u8>,
    },
}

impl Block {
    pub fn kind(&self) -> [u8; 4] {
        match self {
            Block::Info(_) => *b"INF1",
            Block::Data(_) => *b"DAT1",
            Block::Strings(_) => *b"STR1",
            Block::Ids(_) => *b"MID1",
            Block::Flow(_) => *b"FLW1",
            Block::Labels(_) => *b"FLI1",
            Block::Unknown { kind, .. } => *kind,
        }
    }
}

/// A message resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bmg {
    pub big_endian: bool,
    pub charset: Charset,
    /// `reserved0`, `reserved1`, `reserved[2]`, `userWork` (bytes 0x11..0x20), verbatim.
    pub header_rest: [u8; 15],
    /// `dataSize` as stored.
    pub declared_size: u32,
    pub blocks: Vec<Block>,
    /// Bytes the last block's size (and `dataSize`) count that the stored file does not
    /// have: an `FLI1` block whose size is padded to the 32-byte block alignment while
    /// the file ends after its label table (corpus-derived). Normally 0.
    pub missing_tail: u32,
    /// Blocks `numBlocks` counts that the data does not store (the data ends at a block
    /// boundary and `dataSize` is the stored length; corpus-derived). Normally 0.
    pub undeclared_blocks: u32,
}

struct Rd<'a> {
    b: &'a [u8],
    be: bool,
}

impl Rd<'_> {
    fn need(&self, o: usize, n: usize) -> Result<&[u8]> {
        self.b
            .get(
                o..o.checked_add(n)
                    .ok_or(Error::Malformed("offset overflow".into()))?,
            )
            .ok_or(Error::Truncated {
                offset: o,
                needed: n,
                available: self.b.len().saturating_sub(o),
            })
    }
    fn u16(&self, o: usize) -> Result<u16> {
        let s = self.need(o, 2)?;
        Ok(if self.be {
            u16::from_be_bytes([s[0], s[1]])
        } else {
            u16::from_le_bytes([s[0], s[1]])
        })
    }
    fn u32(&self, o: usize) -> Result<u32> {
        let s = self.need(o, 4)?;
        let a = [s[0], s[1], s[2], s[3]];
        Ok(if self.be {
            u32::from_be_bytes(a)
        } else {
            u32::from_le_bytes(a)
        })
    }
}

struct Wr {
    v: Vec<u8>,
    be: bool,
}

impl Wr {
    fn u16(&mut self, x: u16) {
        let b = if self.be {
            x.to_be_bytes()
        } else {
            x.to_le_bytes()
        };
        self.v.extend_from_slice(&b);
    }
    fn u32(&mut self, x: u32) {
        let b = if self.be {
            x.to_be_bytes()
        } else {
            x.to_le_bytes()
        };
        self.v.extend_from_slice(&b);
    }
    fn u32_at(&self, o: usize) -> u32 {
        let b: [u8; 4] = self.v[o..o + 4].try_into().unwrap();
        if self.be {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        }
    }
}

/// True if `data` starts with the message-resource signature.
pub fn is_bmg(data: &[u8]) -> bool {
    data.len() >= HEADER_SIZE && &data[..8] == b"MESGbmg1"
}

impl Bmg {
    /// Strict parse.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < HEADER_SIZE {
            return Err(Error::Truncated {
                offset: 0,
                needed: HEADER_SIZE,
                available: data.len(),
            });
        }
        if &data[..8] != b"MESGbmg1" {
            return Err(Error::BadMagic {
                offset: 0,
                expected: u32::from_be_bytes(*b"MESG"),
                found: u32::from_be_bytes([data[0], data[1], data[2], data[3]]),
            });
        }
        // Byte order: numBlocks is small; pick the reading that is.
        let le_blocks = u32::from_le_bytes([data[12], data[13], data[14], data[15]]);
        let be_blocks = u32::from_be_bytes([data[12], data[13], data[14], data[15]]);
        let be = le_blocks as usize > MAX_BLOCKS && (be_blocks as usize) <= MAX_BLOCKS;
        let r = Rd { b: data, be };
        let declared_size = r.u32(8)?;
        let nblocks = r.u32(12)? as usize;
        if nblocks > MAX_BLOCKS {
            return Err(Error::ResourceLimit {
                resource: "blocks",
                requested: nblocks as u64,
                limit: MAX_BLOCKS as u64,
            });
        }
        let charset = Charset::from_raw(data[16]);
        let mut header_rest = [0u8; 15];
        header_rest.copy_from_slice(&data[17..32]);
        let mut blocks = Vec::with_capacity(nblocks);
        let mut o = HEADER_SIZE;
        let mut missing_tail = 0;
        let mut undeclared_blocks = 0;
        for k in 0..nblocks {
            if k > 0 && o == data.len() && declared_size as usize == data.len() {
                undeclared_blocks = (nblocks - k) as u32;
                break;
            }
            let kind: [u8; 4] = r.need(o, 4)?.try_into().unwrap_or([0; 4]);
            let size = r.u32(o + 4)? as usize;
            if size < 8 {
                return Err(Error::InvalidField {
                    what: "block size",
                    value: size as u64,
                });
            }
            // A last FLI1 whose alignment padding was not stored.
            let have = data.len().saturating_sub(o + 8);
            let cut = k + 1 == nblocks
                && &kind == b"FLI1"
                && size - 8 > have
                && size.is_multiple_of(BLOCK_ALIGN)
                && size - 8 - have < BLOCK_ALIGN;
            let body = if cut {
                let body = &data[o + 8..];
                let n = r.u16(o + 8)? as usize;
                let ns = r.need(o + 10, 1)?[0] as usize;
                if body.len() != 8 + n * ns {
                    return Err(Error::Truncated {
                        offset: o + 8,
                        needed: size - 8,
                        available: have,
                    });
                }
                missing_tail = (size - 8 - have) as u32;
                body
            } else {
                r.need(o + 8, size - 8)?
            };
            blocks.push(parse_block(kind, body, be)?);
            o += 8 + body.len();
        }
        if o != data.len() {
            return Err(Error::Trailing(data.len().saturating_sub(o)));
        }
        let bmg = Bmg {
            big_endian: be,
            charset,
            header_rest,
            declared_size,
            blocks,
            missing_tail,
            undeclared_blocks,
        };
        bmg.validate()?;
        Ok(bmg)
    }

    /// Sizes of the flow blocks as stored: (FLW1, FLI1).
    fn flow_sizes(&self) -> (usize, usize) {
        let mut sizes = (0, 0);
        let last = self.blocks.len().saturating_sub(1);
        for (k, b) in self.blocks.iter().enumerate() {
            let n = block_size(b)
                + if k == last {
                    self.missing_tail as usize
                } else {
                    0
                };
            match b {
                Block::Flow(_) => sizes.0 += n,
                Block::Labels(_) => sizes.1 += n,
                _ => {}
            }
        }
        sizes
    }

    /// Which `dataSize` convention the file uses: what it leaves out of the file length
    /// (nothing, FLW1, or FLW1 and FLI1; the last two are corpus-derived).
    fn size_rule(&self) -> Option<SizeRule> {
        let len = self.file_len();
        let (flw, fli) = self.flow_sizes();
        let d = self.declared_size as usize;
        [SizeRule::Whole, SizeRule::NoFlw, SizeRule::NoFlwFli]
            .into_iter()
            .find(|r| d + r.excluded(flw, fli) == len)
    }

    fn validate(&self) -> Result<()> {
        if self.size_rule().is_none() {
            return Err(Error::InvalidField {
                what: "dataSize",
                value: self.declared_size as u64,
            });
        }
        let info = self
            .info()
            .ok_or(Error::Malformed("no INF1 block".into()))?;
        let pool = self
            .data()
            .ok_or(Error::Malformed("no DAT1 block".into()))?;
        for (i, e) in info.entries.iter().enumerate() {
            if e.offset as usize >= pool.len().max(1) && !(e.offset == 0 && pool.is_empty()) {
                return Err(Error::Malformed(format!(
                    "INF1 entry {i}: offset {:#x} outside DAT1 ({:#x})",
                    e.offset,
                    pool.len()
                )));
            }
        }
        Ok(())
    }

    /// Byte-identical write.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut w = Wr {
            v: Vec::new(),
            be: self.big_endian,
        };
        w.v.extend_from_slice(b"MESGbmg1");
        w.u32(self.declared_size);
        w.u32(self.blocks.len() as u32 + self.undeclared_blocks);
        w.v.push(self.charset.to_raw());
        w.v.extend_from_slice(&self.header_rest);
        let mut last = 0;
        for b in &self.blocks {
            last = w.v.len();
            write_block(b, &mut w)?;
        }
        if self.missing_tail > 0 && !self.blocks.is_empty() {
            let size = w.u32_at(last + 4) + self.missing_tail;
            let sb = if w.be {
                size.to_be_bytes()
            } else {
                size.to_le_bytes()
            };
            w.v[last + 4..last + 8].copy_from_slice(&sb);
        }
        Ok(w.v)
    }

    pub fn info(&self) -> Option<&Info> {
        self.blocks.iter().find_map(|b| match b {
            Block::Info(i) => Some(i),
            _ => None,
        })
    }

    pub fn info_mut(&mut self) -> Option<&mut Info> {
        self.blocks.iter_mut().find_map(|b| match b {
            Block::Info(i) => Some(i),
            _ => None,
        })
    }

    pub fn data(&self) -> Option<&[u8]> {
        self.blocks.iter().find_map(|b| match b {
            Block::Data(d) => Some(d.as_slice()),
            _ => None,
        })
    }

    pub fn strings(&self) -> Option<&[u8]> {
        self.blocks.iter().find_map(|b| match b {
            Block::Strings(d) => Some(d.as_slice()),
            _ => None,
        })
    }

    pub fn ids(&self) -> Option<&MessageIds> {
        self.blocks.iter().find_map(|b| match b {
            Block::Ids(i) => Some(i),
            _ => None,
        })
    }

    pub fn flow(&self) -> Option<&Flow> {
        self.blocks.iter().find_map(|b| match b {
            Block::Flow(f) => Some(f),
            _ => None,
        })
    }

    /// Codec for this resource's messages.
    pub fn codec(&self) -> Result<Codec> {
        let enc = self
            .charset
            .encoding(self.big_endian)
            .ok_or(Error::InvalidField {
                what: "charset",
                value: self.charset.to_raw() as u64,
            })?;
        let mut c = Codec::new(enc, TagStyle::MessageEditor);
        c.big_endian = self.big_endian;
        Ok(c)
    }

    /// Decode every message (in INF1 entry order).
    pub fn messages(&self) -> Result<Vec<Message>> {
        let codec = self.codec()?;
        let pool = self.data().unwrap_or(&[]);
        let info = self
            .info()
            .ok_or(Error::Malformed("no INF1 block".into()))?;
        info.entries
            .iter()
            .map(|e| Ok(codec.decode_terminated(pool, e.offset as usize)?.0))
            .collect()
    }

    /// Strings in the STR1 pool: `(offset, string)` for each NUL-terminated string after
    /// the leading NUL, stopping at the zero padding.
    pub fn string_pool(&self) -> Result<Vec<(u32, Message)>> {
        let Some(pool) = self.strings() else {
            return Ok(Vec::new());
        };
        let codec = Codec::new(self.codec()?.encoding, TagStyle::None);
        let u = codec.encoding.unit();
        let mut out = Vec::new();
        let mut o = u.min(pool.len());
        let end = trimmed_len(pool, u);
        while o < end {
            let (m, n) = codec.decode_terminated(pool, o)?;
            out.push((o as u32, m));
            o += n;
        }
        Ok(out)
    }

    /// Attribute columns of INF1 that look like STR1 offsets: byte positions `p` (within
    /// the attribute bytes, 4-aligned, u32) where every entry's value is a string start in
    /// the STR1 pool and at least one is non-zero. Corpus heuristic, not documented.
    pub fn string_ref_columns(&self) -> Vec<usize> {
        let (Some(info), Ok(pool)) = (self.info(), self.string_pool()) else {
            return Vec::new();
        };
        if pool.is_empty() {
            return Vec::new();
        }
        let starts: HashSet<u32> = pool.iter().map(|p| p.0).chain([0]).collect();
        let w = info.entry_size as usize - 4;
        (0..w.saturating_sub(3))
            .step_by(4)
            .filter(|&p| {
                let vals = info.entries.iter().map(|e| {
                    let a = &e.attributes[p..p + 4];
                    if self.big_endian {
                        u32::from_be_bytes([a[0], a[1], a[2], a[3]])
                    } else {
                        u32::from_le_bytes([a[0], a[1], a[2], a[3]])
                    }
                });
                let mut any = false;
                for v in vals {
                    if !starts.contains(&v) {
                        return false;
                    }
                    any |= v != 0;
                }
                any
            })
            .collect()
    }

    /// Replace all messages and rebuild DAT1 in the converter layout: a leading zero
    /// unit, then each message in entry order (identical messages are not merged), then
    /// zero padding of the block to 32 bytes. INF1 offsets are rewritten; attributes are
    /// kept. `dataSize` keeps its convention (whole file, or whole file minus FLW1).
    pub fn set_messages(&mut self, msgs: &[Message]) -> Result<()> {
        let codec = self.codec()?;
        let n = self.info().map(|i| i.entries.len()).unwrap_or(0);
        if msgs.len() != n {
            return Err(Error::InvalidField {
                what: "message count",
                value: msgs.len() as u64,
            });
        }
        let u = codec.encoding.unit();
        let mut pool = vec![0u8; u];
        let mut offs = Vec::with_capacity(n);
        for m in msgs {
            offs.push(pool.len() as u32);
            pool.extend(codec.encode_terminated(m)?);
        }
        pad_body(&mut pool);
        let rule = self.size_rule().unwrap_or(SizeRule::Whole);
        for b in self.blocks.iter_mut() {
            match b {
                Block::Data(d) => *d = pool.clone(),
                Block::Info(i) => {
                    for (e, o) in i.entries.iter_mut().zip(&offs) {
                        e.offset = *o;
                    }
                }
                _ => {}
            }
        }
        let (flw, fli) = self.flow_sizes();
        self.declared_size = (self.file_len() - rule.excluded(flw, fli)) as u32;
        Ok(())
    }

    /// The DAT1 body the converter layout would produce for the current messages.
    pub fn canonical_data(&self) -> Result<Vec<u8>> {
        let mut c = self.clone();
        let msgs = self.messages()?;
        c.set_messages(&msgs)?;
        Ok(c.data().unwrap_or(&[]).to_vec())
    }

    /// The file length the header and block sizes describe (stored length plus
    /// [`Bmg::missing_tail`]).
    fn file_len(&self) -> usize {
        HEADER_SIZE + self.blocks.iter().map(block_size).sum::<usize>() + self.missing_tail as usize
    }
}

/// What `dataSize` leaves out of the file length.
#[derive(Clone, Copy)]
enum SizeRule {
    Whole,
    NoFlw,
    NoFlwFli,
}

impl SizeRule {
    fn excluded(self, flw: usize, fli: usize) -> usize {
        match self {
            Self::Whole => 0,
            Self::NoFlw => flw,
            Self::NoFlwFli => flw + fli,
        }
    }
}

fn trimmed_len(pool: &[u8], unit: usize) -> usize {
    let mut end = pool.len();
    while end >= unit && pool[end - unit..end].iter().all(|&b| b == 0) {
        end -= unit;
    }
    // keep the terminator of the last string
    (end + unit).min(pool.len())
}

fn pad_body(body: &mut Vec<u8>) {
    while !(body.len() + 8).is_multiple_of(BLOCK_ALIGN) {
        body.push(0);
    }
}

fn block_size(b: &Block) -> usize {
    let mut w = Wr {
        v: Vec::new(),
        be: false,
    };
    // Sizes do not depend on byte order.
    let _ = write_block(b, &mut w);
    w.v.len()
}

fn parse_block(kind: [u8; 4], body: &[u8], be: bool) -> Result<Block> {
    let r = Rd { b: body, be };
    Ok(match &kind {
        b"INF1" => {
            let n = r.u16(0)? as usize;
            let es = r.u16(2)? as usize;
            if es < 4 {
                return Err(Error::InvalidField {
                    what: "INF1 entrySize",
                    value: es as u64,
                });
            }
            let group_id = r.u16(4)?;
            let default_color = r.need(6, 1)?[0];
            let message_id_exp = r.need(7, 1)?[0];
            let table = r.need(8, n.checked_mul(es).ok_or(Error::Malformed("INF1".into()))?)?;
            let entries = table
                .chunks_exact(es)
                .map(|c| {
                    let a = [c[0], c[1], c[2], c[3]];
                    InfoEntry {
                        offset: if be {
                            u32::from_be_bytes(a)
                        } else {
                            u32::from_le_bytes(a)
                        },
                        attributes: c[4..].to_vec(),
                    }
                })
                .collect();
            Block::Info(Info {
                entry_size: es as u16,
                group_id,
                default_color,
                message_id_exp,
                entries,
                padding: body[8 + n * es..].to_vec(),
            })
        }
        b"DAT1" => Block::Data(body.to_vec()),
        b"STR1" => Block::Strings(body.to_vec()),
        b"MID1" => {
            let n = r.u16(0)? as usize;
            let format = r.need(2, 1)?[0];
            let info = r.need(3, 1)?[0];
            let reserved = r.u32(4)?;
            r.need(8, n * 4)?;
            let ids = (0..n).map(|i| r.u32(8 + 4 * i)).collect::<Result<_>>()?;
            Block::Ids(MessageIds {
                format,
                info,
                reserved,
                ids,
                padding: body[8 + 4 * n..].to_vec(),
            })
        }
        b"FLW1" => {
            let nn = r.u16(0)? as usize;
            let nb = r.u16(2)? as usize;
            let reserved = r.u32(4)?;
            let nodes_b = r.need(8, nn * 8)?;
            let nodes = nodes_b
                .chunks_exact(8)
                .map(|c| {
                    let rr = Rd { b: c, be };
                    let u16a = |o| rr.u16(o).unwrap_or(0);
                    match c[0] {
                        1 => FlowNode::Message {
                            group: c[1],
                            message_index: u16a(2),
                            next_node: u16a(4),
                            next_group: c[6],
                            reserved: c[7],
                        },
                        2 => FlowNode::Branch {
                            num_branch: c[1],
                            node_data: u16a(2),
                            user_param: u16a(4),
                            branch_info_index: u16a(6),
                        },
                        _ => FlowNode::Other(c.try_into().unwrap_or([0; 8])),
                    }
                })
                .collect();
            let bi = 8 + nn * 8;
            r.need(bi, nb * 3)?;
            let branch_index = (0..nb).map(|i| r.u16(bi + 2 * i)).collect::<Result<_>>()?;
            let bg = bi + nb * 2;
            Block::Flow(Flow {
                reserved,
                nodes,
                branch_index,
                branch_group: body[bg..bg + nb].to_vec(),
                padding: body[bg + nb..].to_vec(),
            })
        }
        b"FLI1" => {
            let n = r.u16(0)? as usize;
            let node_size = r.need(2, 1)?[0];
            if node_size < 8 {
                return Err(Error::InvalidField {
                    what: "FLI1 nodeSize",
                    value: node_size as u64,
                });
            }
            let reserved0 = r.need(3, 1)?[0];
            let reserved1 = r.u32(4)?;
            let ns = node_size as usize;
            r.need(8, n * ns)?;
            let mut labels = Vec::with_capacity(n);
            let mut extra = Vec::new();
            for i in 0..n {
                let o = 8 + i * ns;
                labels.push(LabelNode {
                    label_id: r.u32(o)?,
                    node_index: r.u16(o + 4)?,
                    reserved: r.u16(o + 6)?,
                });
                extra.extend_from_slice(&body[o + 8..o + ns]);
            }
            extra.extend_from_slice(&body[8 + n * ns..]);
            Block::Labels(FlowLabels {
                node_size,
                reserved0,
                reserved1,
                labels,
                extra,
            })
        }
        _ => Block::Unknown {
            kind,
            body: body.to_vec(),
        },
    })
}

fn write_block(b: &Block, w: &mut Wr) -> Result<()> {
    let start = w.v.len();
    w.v.extend_from_slice(&b.kind());
    w.u32(0);
    match b {
        Block::Info(i) => {
            w.u16(i.entries.len() as u16);
            w.u16(i.entry_size);
            w.u16(i.group_id);
            w.v.push(i.default_color);
            w.v.push(i.message_id_exp);
            for e in &i.entries {
                if e.attributes.len() + 4 != i.entry_size as usize {
                    return Err(Error::InvalidField {
                        what: "INF1 attribute length",
                        value: e.attributes.len() as u64,
                    });
                }
                w.u32(e.offset);
                w.v.extend_from_slice(&e.attributes);
            }
            w.v.extend_from_slice(&i.padding);
        }
        Block::Data(d) | Block::Strings(d) => w.v.extend_from_slice(d),
        Block::Ids(m) => {
            w.u16(m.ids.len() as u16);
            w.v.push(m.format);
            w.v.push(m.info);
            w.u32(m.reserved);
            for &id in &m.ids {
                w.u32(id);
            }
            w.v.extend_from_slice(&m.padding);
        }
        Block::Flow(f) => {
            w.u16(f.nodes.len() as u16);
            w.u16(f.branch_index.len() as u16);
            w.u32(f.reserved);
            for n in &f.nodes {
                match *n {
                    FlowNode::Message {
                        group,
                        message_index,
                        next_node,
                        next_group,
                        reserved,
                    } => {
                        w.v.extend_from_slice(&[1, group]);
                        w.u16(message_index);
                        w.u16(next_node);
                        w.v.extend_from_slice(&[next_group, reserved]);
                    }
                    FlowNode::Branch {
                        num_branch,
                        node_data,
                        user_param,
                        branch_info_index,
                    } => {
                        w.v.extend_from_slice(&[2, num_branch]);
                        w.u16(node_data);
                        w.u16(user_param);
                        w.u16(branch_info_index);
                    }
                    FlowNode::Other(raw) => w.v.extend_from_slice(&raw),
                }
            }
            if f.branch_group.len() != f.branch_index.len() {
                return Err(Error::Malformed(
                    "FLW1 branch arrays differ in length".into(),
                ));
            }
            for &x in &f.branch_index {
                w.u16(x);
            }
            w.v.extend_from_slice(&f.branch_group);
            w.v.extend_from_slice(&f.padding);
        }
        Block::Labels(l) => {
            w.u16(l.labels.len() as u16);
            w.v.push(l.node_size);
            w.v.push(l.reserved0);
            w.u32(l.reserved1);
            let per = l.node_size as usize - 8;
            for (i, n) in l.labels.iter().enumerate() {
                w.u32(n.label_id);
                w.u16(n.node_index);
                w.u16(n.reserved);
                w.v.extend_from_slice(&l.extra[i * per..(i + 1) * per]);
            }
            w.v.extend_from_slice(&l.extra[l.labels.len() * per..]);
        }
        Block::Unknown { body, .. } => w.v.extend_from_slice(body),
    }
    let size = (w.v.len() - start) as u32;
    let sb = if w.be {
        size.to_be_bytes()
    } else {
        size.to_le_bytes()
    };
    w.v[start + 4..start + 8].copy_from_slice(&sb);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::prelude::*;

    fn sample(be: bool) -> Vec<u8> {
        let mut b = Bmg {
            big_endian: be,
            charset: Charset::Utf8,
            header_rest: [0; 15],
            declared_size: 0,
            missing_tail: 0,
            undeclared_blocks: 0,
            blocks: vec![
                Block::Info(Info {
                    entry_size: 8,
                    group_id: 0,
                    default_color: 0,
                    message_id_exp: 0,
                    entries: vec![
                        InfoEntry {
                            offset: 0,
                            attributes: vec![1, 2, 3, 4],
                        },
                        InfoEntry {
                            offset: 0,
                            attributes: vec![5, 6, 7, 8],
                        },
                    ],
                    padding: vec![],
                }),
                Block::Data(vec![0; 24]),
            ],
        };
        let msgs = vec![
            Message::from_escaped("[FF:0000:01]Hello").unwrap(),
            Message::from_escaped("World\n[00:0009]").unwrap(),
        ];
        b.declared_size = 0;
        b.set_messages(&msgs).unwrap();
        b.to_bytes().unwrap()
    }

    #[test]
    fn roundtrip_both_orders() {
        for be in [false, true] {
            let bytes = sample(be);
            assert_eq!(bytes.len() % 32, 0);
            let p = Bmg::parse(&bytes).unwrap();
            assert_eq!(p.big_endian, be);
            assert_eq!(p.to_bytes().unwrap(), bytes);
            let m = p.messages().unwrap();
            assert_eq!(m[0].to_escaped(), "[FF:0000:01]Hello");
            assert_eq!(p.canonical_data().unwrap(), p.data().unwrap());
        }
    }

    #[test]
    fn rejects_truncation() {
        let bytes = sample(false);
        for n in [0, 16, 31, 40, bytes.len() - 1] {
            assert!(Bmg::parse(&bytes[..n]).is_err());
        }
    }

    #[test]
    fn fli1_cut_and_flow_size_rules() {
        // Append an FLI1 block (one label) declared padded to 32 but stored without its
        // last 8 bytes; dataSize counts the declared length.
        let mut d = sample(false);
        let n = u32::from_le_bytes(d[12..16].try_into().unwrap());
        d[12..16].copy_from_slice(&(n + 1).to_le_bytes());
        d.extend_from_slice(b"FLI1");
        d.extend_from_slice(&32u32.to_le_bytes());
        d.extend_from_slice(&[1, 0, 8, 0, 0, 0, 0, 0]);
        d.extend_from_slice(&[7, 0, 0, 0, 0, 0, 0, 0]);
        let logical = d.len() as u32 + 8;
        d[8..12].copy_from_slice(&logical.to_le_bytes());
        let b = Bmg::parse(&d).unwrap();
        assert_eq!(b.missing_tail, 8);
        assert_eq!(b.to_bytes().unwrap(), d);
        // dataSize leaving out FLI1 (no FLW1 here: FLW1 + FLI1 = FLI1) is accepted too.
        let mut e = d.clone();
        e[8..12].copy_from_slice(&(logical - 32).to_le_bytes());
        assert_eq!(Bmg::parse(&e).unwrap().to_bytes().unwrap(), e);
        // A cut inside the label table is still an error.
        let short = &d[..d.len() - 1];
        assert!(Bmg::parse(short).is_err());
    }

    #[test]
    fn undeclared_last_block() {
        let mut d = sample(false);
        let n = u32::from_le_bytes(d[12..16].try_into().unwrap());
        d[12..16].copy_from_slice(&(n + 1).to_le_bytes());
        let b = Bmg::parse(&d).unwrap();
        assert_eq!(b.undeclared_blocks, 1);
        assert_eq!(b.blocks.len() as u32, n);
        assert_eq!(b.to_bytes().unwrap(), d);
        // dataSize past the stored data (a truncated file) is still an error.
        let mut e = d.clone();
        let len = e.len() as u32 + 32;
        e[8..12].copy_from_slice(&len.to_le_bytes());
        assert!(Bmg::parse(&e).is_err());
    }
}
