//! NITRO-System archives (`NARC`).
//!
//! An archive is a NITRO-System binary file (16-byte file header, then data blocks)
//! holding three blocks, in this order:
//!
//! * `FATB` — the file allocation table: `numFiles:u16`, `reserved:u16`, then one
//!   `{ fileTop:u32, fileBottom:u32 }` record per file id, offsets relative to the start
//!   of the `FIMG` payload;
//! * `FNTB` — the file name table: the same directory table + entry name table as the
//!   cartridge filesystem, followed by alignment padding (0xFF) that places the first
//!   file image on the archive's alignment boundary;
//! * `FIMG` — the file images, each aligned to 4, 8, 16 or 32 bytes with 0xFF padding
//!   between them.
//!
//! An archive built without names (`nnsarc -n`) has a name table holding only the
//! root directory; its files are reached by id.
//!
//! Sources (official Nintendo material only): NITRO-System *Archive Format* manual
//! (`Foundation/ArchiveFormat.pdf`, Ver 1.1.0, 2007-11-26), sections 3–6; NITRO-System
//! *Archiver* manual (`Foundation/Archiver.pdf`) for the `nnsarc` alignment option
//! (`-A 4|8|16|32`, default 4) and the no-name-table option (`-n`); and
//! `include/nnsys/fnd/archive.h` (`NNSiFndArchiveHeader`, `NNSiFndArchiveFatData`,
//! `NNSiFndArchiveFatEntry`). The name table is the ROM filesystem's, parsed by
//! [`nds_fs::Fnt`]; the allocation records by [`nds_fs::Fat`].
//!
//! [`Narc::parse`] keeps every stored byte (header extension, name-table padding,
//! inter-file gaps, block slack, bytes past `fileSize`), so [`Narc::to_bytes`] is
//! byte-identical to its input. [`Repacker`] rewrites an archive with replaced files
//! in the canonical `nnsarc` layout ([`Layout`]); [`NarcBuilder`] makes new archives.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use nds_fs::fnt::{NamedDir, DIR_RECORD_LEN, MAX_DIRS, MAX_NAME_LEN};
use nds_fs::{Fat, FatEntry, Fnt, FntDir, FntEntry, FntEntryKind, FsError, ROOT_DIR_ID};
use std::borrow::Cow;

use nds_nitro::{
    NitroError, NitroFile, Signature, BLOCK_HEADER_SIZE, BYTE_ORDER_LITTLE, FILE_HEADER_SIZE,
};

/// File signature, stored in reading order (`ArchiveFormat.pdf` §3.1.1).
pub const SIGNATURE: [u8; 4] = *b"NARC";
/// Archive format version 1.0 (`ArchiveFormat.pdf` §3.1.3).
pub const VERSION_1_0: u16 = 0x0100;
/// `FATB` block kind as stored (the `u32` constant `'FATB'`, little-endian).
pub const KIND_FATB: [u8; 4] = *b"BTAF";
/// `FNTB` block kind as stored.
pub const KIND_FNTB: [u8; 4] = *b"BTNF";
/// `FIMG` block kind as stored.
pub const KIND_FIMG: [u8; 4] = *b"GMIF";
/// File alignments `nnsarc -A` accepts (`Archiver.pdf` §3.3); 4 is the default.
pub const ALIGNMENTS: [usize; 4] = [4, 8, 16, 32];
/// Default file alignment.
pub const DEFAULT_ALIGNMENT: usize = 4;
/// Padding byte between file images and after the name table (`ArchiveFormat.pdf`
/// §5.1.5, §6.1.2).
pub const PADDING_BYTE: u8 = 0xFF;
/// `byteOrder` as shipped archives store it: the bytes `FE FF`, which read 0xFFFE
/// little-endian, while the data is little-endian. The manual (§3.1.2) documents the
/// mark stored as `FF FE` (0xFEFF), the convention of other NITRO-System files.
pub const BYTE_ORDER_MARK_SWAPPED: u16 = 0xFFFE;
/// `byteOrder` values accepted; the stored one is kept.
pub const BYTE_ORDERS: [u16; 2] = [BYTE_ORDER_MARK_SWAPPED, BYTE_ORDER_LITTLE];

/// The input with a swapped byte-order mark normalized to 0xFEFF, so the shared
/// NITRO-System framing parser (which accepts only 0xFEFF) can read it; returns the
/// stored mark too. Only the swapped case copies.
fn normalize_byte_order(data: &[u8]) -> (Cow<'_, [u8]>, Option<u16>) {
    match data.get(4..6) {
        Some([0xFE, 0xFF]) => {
            let mut owned = data.to_vec();
            owned[4..6].copy_from_slice(&BYTE_ORDER_LITTLE.to_le_bytes());
            (Cow::Owned(owned), Some(BYTE_ORDER_MARK_SWAPPED))
        }
        Some(b) => (Cow::Borrowed(data), Some(u16::from_le_bytes([b[0], b[1]]))),
        None => (Cow::Borrowed(data), None),
    }
}
/// Largest number of files (file ids 0x0000..=0xEFFF, `ArchiveFormat.pdf` §4.1).
pub const MAX_FILES: usize = nds_fs::fat::MAX_FILES;
/// Bytes of `numFiles` + `reserved` before the allocation records.
const FAT_PREFIX_LEN: usize = 4;
/// Root `dirEntryStart` in an archive without names (`nnsarc -n`, `Archiver.pdf`
/// §3.10: "the name table holds only the root directory"). Shipped archives store
/// just the 8-byte root record and point its entry run at offset 4, inside the record,
/// where the low byte of `dirEntryFileID` (0) reads as the run's terminating
/// zero-length entry (`ArchiveFormat.pdf` §5.1.4).
pub const UNNAMED_ROOT_ENTRY_START: u32 = 4;

/// True for the root-only table of an archive without names, in the shipped form.
fn is_unnamed_root(fnt: &Fnt) -> bool {
    matches!(fnt.dirs.as_slice(), [root]
        if root.entries.is_empty()
            && root.entry_start == UNNAMED_ROOT_ENTRY_START
            && root.first_file_id & 0xFF == 0
            && root.parent == 1)
}

/// Parse the name table, accepting the shipped root-only form that
/// [`nds_fs::Fnt::parse`] (which requires runs to start after the directory table)
/// rejects.
fn parse_fnt(payload: &[u8]) -> Result<Fnt, NarcError> {
    if payload.len() >= DIR_RECORD_LEN {
        let start = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
        let first = u16::from_le_bytes([payload[4], payload[5]]);
        let count = u16::from_le_bytes([payload[6], payload[7]]);
        if start == UNNAMED_ROOT_ENTRY_START && count == 1 {
            let fnt = Fnt {
                dirs: vec![FntDir {
                    entry_start: start,
                    first_file_id: first,
                    parent: count,
                    entries: Vec::new(),
                }],
            };
            if !is_unnamed_root(&fnt) {
                return Err(malformed(format!(
                    "root entry run at offset 4 does not terminate (dirEntryFileID {first:#06x})"
                )));
            }
            return Ok(fnt);
        }
    }
    Ok(Fnt::parse(payload)?)
}

/// The stored name table: the shipped 8-byte root record for an archive without
/// names, otherwise the canonical packed layout.
fn fnt_bytes(fnt: &Fnt) -> Result<Vec<u8>, NarcError> {
    if is_unnamed_root(fnt) {
        let root = &fnt.dirs[0];
        let mut b = Vec::with_capacity(DIR_RECORD_LEN);
        b.extend_from_slice(&root.entry_start.to_le_bytes());
        b.extend_from_slice(&root.first_file_id.to_le_bytes());
        b.extend_from_slice(&root.parent.to_le_bytes());
        return Ok(b);
    }
    Ok(fnt.to_bytes()?)
}

fn fnt_is_canonical(fnt: &Fnt) -> bool {
    is_unnamed_root(fnt) || fnt.is_canonical()
}

/// Parse, lookup, extraction or build failure.
#[derive(Debug)]
pub enum NarcError {
    /// The NITRO-System framing is invalid.
    Framing(NitroError),
    /// The name or allocation table is invalid.
    Table(FsError),
    /// The archive structure is inconsistent.
    Malformed(String),
    /// Something the documented format does not cover.
    Unsupported(String),
    /// No file with this id.
    NoSuchFile(usize),
    /// No file at this path.
    NoSuchPath(String),
    /// The requested archive cannot be built.
    Build(String),
    /// Host I/O failed.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl fmt::Display for NarcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Framing(e) => write!(f, "NARC framing: {e}"),
            Self::Table(e) => write!(f, "NARC table: {e}"),
            Self::Malformed(m) => write!(f, "malformed NARC: {m}"),
            Self::Unsupported(m) => write!(f, "unsupported NARC: {m}"),
            Self::NoSuchFile(id) => write!(f, "no file with id {id}"),
            Self::NoSuchPath(p) => write!(f, "no such path: {p}"),
            Self::Build(m) => write!(f, "NARC build: {m}"),
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl std::error::Error for NarcError {}

impl From<NitroError> for NarcError {
    fn from(e: NitroError) -> Self {
        Self::Framing(e)
    }
}

impl From<FsError> for NarcError {
    fn from(e: FsError) -> Self {
        Self::Table(e)
    }
}

fn malformed(m: impl Into<String>) -> NarcError {
    NarcError::Malformed(m.into())
}

/// True when `data` starts with a NARC file header.
pub fn is_narc(data: &[u8]) -> bool {
    data.len() >= FILE_HEADER_SIZE
        && data[..4] == SIGNATURE
        && BYTE_ORDERS.contains(&u16::from_le_bytes([data[4], data[5]]))
}

/// One file of an archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member<'a> {
    pub id: u16,
    /// Full path (`/dir/name`) when the archive has a name table.
    pub path: Option<&'a str>,
    /// Offset of the first byte within the `FIMG` payload.
    pub start: u32,
    /// Offset one past the last byte within the `FIMG` payload.
    pub end: u32,
    pub data: &'a [u8],
}

/// How the name table was stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameTableLayout {
    /// The canonical packed layout [`nds_fs::Fnt::to_bytes`] produces, followed by
    /// `padding` (normally 0xFF alignment fill).
    Canonical { padding: Vec<u8> },
    /// Any other arrangement, kept verbatim.
    Raw(Vec<u8>),
}

/// A parsed archive. Every stored byte is retained.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Narc {
    /// `byteOrder` as read little-endian (one of [`BYTE_ORDERS`]).
    pub byte_order: u16,
    /// `version` (0x0100).
    pub version: u16,
    /// Bytes between the 16-byte file header and `headerSize` (empty in version 1.0).
    pub header_extension: Vec<u8>,
    /// `FATB` `reserved` field.
    pub fat_reserved: u16,
    /// Allocation records, offsets relative to the `FIMG` payload.
    pub fat: Fat,
    /// The directory tree.
    pub fnt: Fnt,
    /// How the `FNTB` payload was laid out.
    pub fnt_layout: NameTableLayout,
    /// The `FIMG` payload: every file image with the padding between them.
    pub image: Vec<u8>,
    /// Bytes after the last block but inside `fileSize` (normally empty).
    pub slack: Vec<u8>,
    /// Bytes after `fileSize` in the input (normally empty).
    pub trailing: Vec<u8>,
    /// Path per file id (`None` everywhere for an archive without names).
    paths: Vec<Option<String>>,
    dirs: Vec<NamedDir>,
}

impl Narc {
    /// Parse and validate an archive.
    pub fn parse(data: &[u8]) -> Result<Self, NarcError> {
        let (normalized, stored_mark) = normalize_byte_order(data);
        let file = NitroFile::parse(&normalized)?;
        if file.header.signature.as_stored() != SIGNATURE {
            return Err(NitroError::UnexpectedSignature {
                expected: SIGNATURE,
                found: file.header.signature,
            }
            .into());
        }
        if file.header.version != VERSION_1_0 {
            return Err(NarcError::Unsupported(format!(
                "version {:#06x} (only 1.0 = 0x0100 is documented)",
                file.header.version
            )));
        }
        let kinds = [KIND_FATB, KIND_FNTB, KIND_FIMG];
        if file.blocks.len() != kinds.len() {
            return Err(NarcError::Unsupported(format!(
                "{} data blocks (version 1.0 has exactly 3)",
                file.blocks.len()
            )));
        }
        for (block, kind) in file.blocks.iter().zip(kinds) {
            if block.kind.as_stored() != kind {
                return Err(malformed(format!(
                    "block at {:#x} is {:?}, expected {:?}",
                    block.offset,
                    String::from_utf8_lossy(&block.kind.reversed()),
                    String::from_utf8_lossy(&Signature(kind).reversed()),
                )));
            }
        }
        let (fatb, fntb, fimg) = (&file.blocks[0], &file.blocks[1], &file.blocks[2]);

        // FATB: numFiles, reserved, then exactly numFiles records.
        let fat_payload = fatb.payload;
        if fat_payload.len() < FAT_PREFIX_LEN {
            return Err(malformed("FATB is shorter than its 4-byte prefix"));
        }
        let num_files = u16::from_le_bytes([fat_payload[0], fat_payload[1]]) as usize;
        let fat_reserved = u16::from_le_bytes([fat_payload[2], fat_payload[3]]);
        let records = &fat_payload[FAT_PREFIX_LEN..];
        let want = num_files * nds_fs::fat::FAT_ENTRY_LEN;
        if records.len() != want {
            return Err(malformed(format!(
                "FATB holds {} record bytes but numFiles {num_files} needs {want}",
                records.len()
            )));
        }
        let fat = Fat::parse(records, fimg.payload.len())?;

        // FNTB: the directory tree, then padding.
        let fnt_payload = fntb.payload;
        let fnt = parse_fnt(fnt_payload)?;
        let tree = fnt.resolve()?;
        let canonical = fnt_bytes(&fnt)?;
        let fnt_layout = if fnt_is_canonical(&fnt) && fnt_payload.starts_with(&canonical) {
            NameTableLayout::Canonical {
                padding: fnt_payload[canonical.len()..].to_vec(),
            }
        } else {
            NameTableLayout::Raw(fnt_payload.to_vec())
        };

        let mut paths: Vec<Option<String>> = vec![None; num_files];
        for named in &tree.files {
            let slot = paths.get_mut(named.file_id as usize).ok_or_else(|| {
                malformed(format!(
                    "{} names file id {} but FATB has {num_files} files",
                    named.path, named.file_id
                ))
            })?;
            *slot = Some(named.path.clone());
        }
        if !tree.files.is_empty() && tree.files.len() != num_files {
            return Err(malformed(format!(
                "name table names {} of {num_files} files",
                tree.files.len()
            )));
        }

        Ok(Self {
            byte_order: stored_mark.unwrap_or(file.header.byte_order),
            version: file.header.version,
            header_extension: file.header_extension().to_vec(),
            fat_reserved,
            fat,
            fnt,
            fnt_layout,
            image: fimg.payload.to_vec(),
            slack: file.slack().to_vec(),
            trailing: file.trailing.to_vec(),
            paths,
            dirs: tree.dirs,
        })
    }

    /// Number of files.
    pub fn len(&self) -> usize {
        self.fat.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fat.is_empty()
    }

    /// True when the name table names every file.
    pub fn has_names(&self) -> bool {
        self.paths.iter().any(Option::is_some)
    }

    /// Every directory, indexed by `dir_id - 0xF000`.
    pub fn dirs(&self) -> &[NamedDir] {
        &self.dirs
    }

    /// Path of file `id`, if named.
    pub fn path(&self, id: u16) -> Option<&str> {
        self.paths.get(id as usize).and_then(|p| p.as_deref())
    }

    /// Bytes of file `id`.
    pub fn file(&self, id: u16) -> Option<&[u8]> {
        let e = self.fat.get(id)?;
        self.image.get(e.start as usize..e.end as usize)
    }

    /// One file with its path and extent.
    pub fn member(&self, id: u16) -> Option<Member<'_>> {
        let e = self.fat.get(id)?;
        Some(Member {
            id,
            path: self.path(id),
            start: e.start,
            end: e.end,
            data: self.file(id)?,
        })
    }

    /// Every file, in id order.
    pub fn members(&self) -> impl Iterator<Item = Member<'_>> {
        (0..self.len()).filter_map(|id| self.member(id as u16))
    }

    /// Look a file up by path (case-sensitive; leading `/` optional).
    pub fn lookup(&self, path: &str) -> Option<Member<'_>> {
        let key = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        let id = self.paths.iter().position(|p| p.as_deref() == Some(&key))?;
        self.member(id as u16)
    }

    /// The `FNTB` payload as stored.
    pub fn fnt_payload(&self) -> Result<Vec<u8>, NarcError> {
        Ok(match &self.fnt_layout {
            NameTableLayout::Canonical { padding } => {
                let mut b = fnt_bytes(&self.fnt)?;
                b.extend_from_slice(padding);
                b
            }
            NameTableLayout::Raw(raw) => raw.clone(),
        })
    }

    /// Serialize; byte-identical to the parsed input.
    pub fn to_bytes(&self) -> Result<Vec<u8>, NarcError> {
        let mut fat_payload = Vec::with_capacity(FAT_PREFIX_LEN + self.fat.len() * 8);
        let count = u16::try_from(self.fat.len())
            .ok()
            .filter(|&n| (n as usize) <= MAX_FILES)
            .ok_or_else(|| NarcError::Build(format!("{} files", self.fat.len())))?;
        fat_payload.extend_from_slice(&count.to_le_bytes());
        fat_payload.extend_from_slice(&self.fat_reserved.to_le_bytes());
        fat_payload.extend_from_slice(&self.fat.to_bytes());
        let fnt_payload = self.fnt_payload()?;

        let header_size = FILE_HEADER_SIZE + self.header_extension.len();
        let blocks: [(&[u8; 4], &[u8]); 3] = [
            (&KIND_FATB, &fat_payload),
            (&KIND_FNTB, &fnt_payload),
            (&KIND_FIMG, &self.image),
        ];
        let mut file_size = header_size + self.slack.len();
        for (_, p) in &blocks {
            file_size = file_size
                .checked_add(BLOCK_HEADER_SIZE + p.len())
                .ok_or_else(|| NarcError::Build("archive size overflows".into()))?;
        }
        let file_size32 = u32::try_from(file_size)
            .map_err(|_| NarcError::Build("archive exceeds 4 GiB".into()))?;
        let header_size16 = u16::try_from(header_size)
            .map_err(|_| NarcError::Build("header extension too long".into()))?;

        let mut out = Vec::with_capacity(file_size + self.trailing.len());
        out.extend_from_slice(&SIGNATURE);
        out.extend_from_slice(&self.byte_order.to_le_bytes());
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&file_size32.to_le_bytes());
        out.extend_from_slice(&header_size16.to_le_bytes());
        out.extend_from_slice(&(blocks.len() as u16).to_le_bytes());
        out.extend_from_slice(&self.header_extension);
        for (kind, payload) in blocks {
            let size = u32::try_from(BLOCK_HEADER_SIZE + payload.len())
                .map_err(|_| NarcError::Build("block exceeds 4 GiB".into()))?;
            out.extend_from_slice(kind);
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(payload);
        }
        out.extend_from_slice(&self.slack);
        out.extend_from_slice(&self.trailing);
        Ok(out)
    }

    /// Offset of the `FIMG` payload within the archive.
    pub fn image_offset(&self) -> Result<usize, NarcError> {
        Ok(FILE_HEADER_SIZE
            + self.header_extension.len()
            + BLOCK_HEADER_SIZE
            + FAT_PREFIX_LEN
            + self.fat.len() * 8
            + BLOCK_HEADER_SIZE
            + self.fnt_payload()?.len()
            + BLOCK_HEADER_SIZE)
    }

    /// The canonical layout this archive was written in, if any: the smallest
    /// alignment `A` in [`ALIGNMENTS`] (then padding byte, then [`TailPolicy`] in
    /// declaration order) for which [`Layout::assemble`] reproduces the stored bytes
    /// exactly (files in id order, each at the next `A` boundary).
    pub fn detect_layout(&self) -> Option<Layout> {
        let files: Vec<&[u8]> = (0..self.len())
            .map(|id| self.file(id as u16).unwrap_or_default())
            .collect();
        let original = self.to_bytes().ok()?;
        for alignment in ALIGNMENTS {
            for pad in candidate_pads(self) {
                for tail in [TailPolicy::Aligned, TailPolicy::Unpadded] {
                    let layout = Layout {
                        alignment,
                        padding: pad,
                        tail,
                        byte_order: self.byte_order,
                    };
                    if let Ok(narc) = layout.assemble(self.version, &self.fnt, &files) {
                        if narc.to_bytes().ok().as_deref() == Some(original.as_slice()) {
                            return Some(layout);
                        }
                    }
                }
            }
        }
        None
    }

    /// Write every file under `out_dir`: named files at their archive path, unnamed
    /// ones as `file_NNNNN.bin`. Returns the number of files written.
    pub fn extract(&self, out_dir: &Path) -> Result<usize, NarcError> {
        let mut written = 0;
        for m in self.members() {
            let dest = self.extract_path(m.id)?;
            write_file(&out_dir.join(dest), m.data)?;
            written += 1;
        }
        Ok(written)
    }

    /// Where [`Narc::extract`] writes file `id`, relative to the output root.
    ///
    /// Each stored name component becomes one host component via [`host_component`]
    /// (names the format forbids, such as a drive prefix `C:` some archivers stored, are
    /// escaped rather than refused).
    pub fn extract_path(&self, id: u16) -> Result<PathBuf, NarcError> {
        Ok(match self.path(id) {
            Some(p) => {
                let mut out = PathBuf::new();
                for part in p.split('/').filter(|s| !s.is_empty()) {
                    out.push(host_component(part));
                }
                out
            }
            None => PathBuf::from(format!("file_{id:05}.bin")),
        })
    }

    /// A neutral JSON listing: version, layout, and every file's id, path, extent.
    pub fn manifest(&self) -> serde_json::Value {
        let layout = self.detect_layout();
        serde_json::json!({
            "format": "NARC",
            "version": format!("{}.{}", self.version >> 8, self.version & 0xFF),
            "files": self.len(),
            "named": self.has_names(),
            "directories": self.dirs.len(),
            "layout": layout.map(|l| serde_json::json!({
                "alignment": l.alignment,
                "padding": l.padding,
                "tail": match l.tail { TailPolicy::Unpadded => "unpadded", TailPolicy::Aligned => "aligned" },
                "byte_order": format!("{:#06x}", l.byte_order),
            })),
            "entries": self.members().map(|m| serde_json::json!({
                "id": m.id,
                "path": m.path,
                "start": m.start,
                "end": m.end,
                "size": m.end - m.start,
            })).collect::<Vec<_>>(),
        })
    }
}

/// A stored name as one safe host path component: printable ASCII other than the
/// characters the format forbids (`\ / : ; * ? " < > |`; `ArchiveFormat.pdf` defers to
/// the ROM filesystem rules) passes through; every other byte, and `%` itself, becomes
/// `%XX`; `.` and `..` become `%2E` / `%2E%2E`. The mapping is reversible for ASCII
/// names (non-ASCII bytes already read as U+FFFD in the stored path).
pub fn host_component(name: &str) -> String {
    if name == "." || name == ".." {
        return "%2E".repeat(name.len());
    }
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if (0x20..0x7F).contains(&b) && !b"\\/:;*?\"<>|%".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn candidate_pads(narc: &Narc) -> Vec<u8> {
    let mut pads = vec![PADDING_BYTE];
    // Use the first padding byte actually stored, if it differs from the documented one.
    let first_gap = narc
        .fat
        .entries
        .windows(2)
        .find(|w| w[1].start > w[0].end)
        .and_then(|w| narc.image.get(w[0].end as usize).copied());
    let first_fnt_pad = match &narc.fnt_layout {
        NameTableLayout::Canonical { padding } => padding.first().copied(),
        NameTableLayout::Raw(_) => None,
    };
    for b in [first_gap, first_fnt_pad].into_iter().flatten() {
        if !pads.contains(&b) {
            pads.push(b);
        }
    }
    pads
}

/// What follows the last file image in `FIMG`.
///
/// The manual does not say; shipped archives pad the block to the alignment
/// boundary ([`TailPolicy::Aligned`], the default), so the archive size stays a
/// multiple of the alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TailPolicy {
    /// The block is padded so it ends on the alignment boundary.
    Aligned,
    /// The block ends right after the last file.
    Unpadded,
}

/// The canonical `nnsarc` layout: files in id order, each starting on the next
/// `alignment` boundary of the archive, gaps and the name-table tail filled with
/// `padding`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// One of [`ALIGNMENTS`].
    pub alignment: usize,
    /// Fill byte ([`PADDING_BYTE`] in archives built by `nnsarc`).
    pub padding: u8,
    pub tail: TailPolicy,
    /// `byteOrder` to store (one of [`BYTE_ORDERS`]).
    pub byte_order: u16,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            alignment: DEFAULT_ALIGNMENT,
            padding: PADDING_BYTE,
            tail: TailPolicy::Aligned,
            byte_order: BYTE_ORDER_MARK_SWAPPED,
        }
    }
}

fn align_up(v: usize, a: usize) -> Result<usize, NarcError> {
    formatkit_core::checked_align_up(v, a)
        .ok_or_else(|| NarcError::Build(format!("offset {v:#x} overflows aligning to {a}")))
}

impl Layout {
    /// Assemble an archive from a directory tree and the file images in id order.
    pub fn assemble(&self, version: u16, fnt: &Fnt, files: &[&[u8]]) -> Result<Narc, NarcError> {
        if !ALIGNMENTS.contains(&self.alignment) {
            return Err(NarcError::Build(format!(
                "alignment {} is not one of 4, 8, 16, 32",
                self.alignment
            )));
        }
        if files.len() > MAX_FILES {
            return Err(NarcError::Build(format!(
                "{} files exceed the 0xF000 file-id space",
                files.len()
            )));
        }
        let a = self.alignment;
        let table = fnt_bytes(fnt)?;
        // FIMG payload offset before name-table padding.
        let fimg_unpadded = FILE_HEADER_SIZE
            + BLOCK_HEADER_SIZE
            + FAT_PREFIX_LEN
            + files.len() * 8
            + BLOCK_HEADER_SIZE
            + table.len()
            + BLOCK_HEADER_SIZE;
        let fnt_pad = align_up(fimg_unpadded, a)? - fimg_unpadded;

        let mut image = Vec::new();
        let mut entries = Vec::with_capacity(files.len());
        for (i, data) in files.iter().enumerate() {
            if i > 0 {
                let next = align_up(image.len(), a)?;
                image.resize(next, self.padding);
            }
            let start = image.len();
            image.extend_from_slice(data);
            let to32 = |v: usize| {
                u32::try_from(v).map_err(|_| NarcError::Build("archive exceeds 4 GiB".into()))
            };
            entries.push(FatEntry {
                start: to32(start)?,
                end: to32(image.len())?,
            });
        }
        if self.tail == TailPolicy::Aligned {
            let next = align_up(image.len(), a)?;
            image.resize(next, self.padding);
        }

        if !BYTE_ORDERS.contains(&self.byte_order) {
            return Err(NarcError::Build(format!(
                "byte order {:#06x} is not a little-endian mark",
                self.byte_order
            )));
        }
        let mut narc = Narc {
            byte_order: self.byte_order,
            version,
            header_extension: Vec::new(),
            fat_reserved: 0,
            fat: Fat { entries },
            fnt: fnt.clone(),
            fnt_layout: NameTableLayout::Canonical {
                padding: vec![self.padding; fnt_pad],
            },
            image,
            slack: Vec::new(),
            trailing: Vec::new(),
            paths: Vec::new(),
            dirs: Vec::new(),
        };
        // Re-derive paths and validate the tree against the file count.
        let bytes = narc.to_bytes()?;
        narc = Narc::parse(&bytes)?;
        Ok(narc)
    }
}

/// Rewrites an archive with replaced files, keeping its name table.
///
/// The output uses the canonical layout ([`Layout`]); the archive's own layout is
/// detected with [`Narc::detect_layout`], so an archive written by `nnsarc` and
/// repacked unmodified is byte-identical. Archives whose stored layout is not
/// canonical are rewritten canonically with the default layout unless one is given
/// with [`Repacker::layout`].
#[derive(Debug, Clone)]
pub struct Repacker<'a> {
    narc: &'a Narc,
    replaced: BTreeMap<u16, Vec<u8>>,
    layout: Option<Layout>,
}

impl<'a> Repacker<'a> {
    pub fn new(narc: &'a Narc) -> Self {
        Self {
            narc,
            replaced: BTreeMap::new(),
            layout: None,
        }
    }

    /// Override the output layout.
    pub fn layout(&mut self, layout: Layout) -> &mut Self {
        self.layout = Some(layout);
        self
    }

    /// Replace the contents of file `id`.
    pub fn replace(&mut self, id: u16, data: Vec<u8>) -> Result<&mut Self, NarcError> {
        if id as usize >= self.narc.len() {
            return Err(NarcError::NoSuchFile(id as usize));
        }
        self.replaced.insert(id, data);
        Ok(self)
    }

    /// Replace the contents of the file at `path`.
    pub fn replace_path(&mut self, path: &str, data: Vec<u8>) -> Result<&mut Self, NarcError> {
        let id = self
            .narc
            .lookup(path)
            .ok_or_else(|| NarcError::NoSuchPath(path.to_string()))?
            .id;
        self.replace(id, data)
    }

    /// Build the new archive.
    pub fn build(&self) -> Result<Narc, NarcError> {
        let layout = self
            .layout
            .or_else(|| self.narc.detect_layout())
            .unwrap_or_default();
        let files: Vec<&[u8]> = (0..self.narc.len() as u16)
            .map(|id| match self.replaced.get(&id) {
                Some(d) => d.as_slice(),
                None => self.narc.file(id).unwrap_or_default(),
            })
            .collect();
        layout.assemble(self.narc.version, &self.narc.fnt, &files)
    }
}

/// Builds a new archive from paths and contents.
///
/// Directory ids are assigned depth-first in insertion order (the root is 0xF000);
/// within each directory, entries keep insertion order (or sorted order with
/// [`NarcBuilder::sorted`], like `nnsarc -s`), files get consecutive ids, and each
/// directory's files are numbered before its subdirectories' files.
#[derive(Debug, Clone, Default)]
pub struct NarcBuilder {
    root: DirNode,
    unnamed: Vec<Vec<u8>>,
    named: bool,
    sorted: bool,
    layout: Layout,
}

#[derive(Debug, Clone, Default)]
struct DirNode {
    /// Entries in insertion order: (name, child).
    entries: Vec<(Vec<u8>, Node)>,
}

#[derive(Debug, Clone)]
enum Node {
    File(Vec<u8>),
    Dir(DirNode),
}

impl NarcBuilder {
    /// An empty archive with a name table and the default layout.
    pub fn new() -> Self {
        Self {
            named: true,
            ..Self::default()
        }
    }

    /// An archive without a name table (`nnsarc -n`): files are reached by id only.
    pub fn without_names() -> Self {
        Self {
            named: false,
            ..Self::default()
        }
    }

    pub fn layout(mut self, layout: Layout) -> Self {
        self.layout = layout;
        self
    }

    pub fn alignment(mut self, alignment: usize) -> Self {
        self.layout.alignment = alignment;
        self
    }

    /// Sort each directory's entries by name before numbering (`nnsarc -s`).
    pub fn sorted(mut self, sorted: bool) -> Self {
        self.sorted = sorted;
        self
    }

    /// Add a file at `/`-separated `path` (named archives) — intermediate
    /// directories are created. For an archive without names the path is ignored and
    /// the file takes the next id.
    pub fn add(&mut self, path: &str, data: Vec<u8>) -> Result<&mut Self, NarcError> {
        if !self.named {
            self.unnamed.push(data);
            return Ok(self);
        }
        let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        let Some((leaf, dirs)) = parts.split_last() else {
            return Err(NarcError::Build(format!("empty path {path:?}")));
        };
        for part in &parts {
            nds_fs::safe_component(part, path)?;
            if part.len() > MAX_NAME_LEN {
                return Err(NarcError::Build(format!(
                    "{path}: name longer than 127 bytes"
                )));
            }
        }
        let mut dir = &mut self.root;
        for d in dirs {
            let pos = dir.entries.iter().position(|(n, _)| n == d.as_bytes());
            let idx = match pos {
                Some(i) => i,
                None => {
                    dir.entries
                        .push((d.as_bytes().to_vec(), Node::Dir(DirNode::default())));
                    dir.entries.len() - 1
                }
            };
            dir = match &mut dir.entries[idx].1 {
                Node::Dir(sub) => sub,
                Node::File(_) => {
                    return Err(NarcError::Build(format!("{path}: {d} is a file")));
                }
            };
        }
        if dir.entries.iter().any(|(n, _)| n == leaf.as_bytes()) {
            return Err(NarcError::Build(format!("{path} added twice")));
        }
        dir.entries
            .push((leaf.as_bytes().to_vec(), Node::File(data)));
        Ok(self)
    }

    /// Build the archive.
    pub fn build(&self) -> Result<Narc, NarcError> {
        if !self.named {
            let fnt = Fnt {
                dirs: vec![FntDir {
                    entry_start: UNNAMED_ROOT_ENTRY_START,
                    first_file_id: 0,
                    parent: 1,
                    entries: Vec::new(),
                }],
            };
            let files: Vec<&[u8]> = self.unnamed.iter().map(Vec::as_slice).collect();
            return self.layout.assemble(VERSION_1_0, &fnt, &files);
        }
        // Assign directory ids depth-first.
        let mut order: Vec<&DirNode> = Vec::new();
        let mut parents: Vec<u16> = Vec::new();
        let mut child_ids: Vec<Vec<u16>> = Vec::new();
        fn visit<'n>(
            node: &'n DirNode,
            parent: u16,
            sorted: bool,
            order: &mut Vec<&'n DirNode>,
            parents: &mut Vec<u16>,
            child_ids: &mut Vec<Vec<u16>>,
        ) -> Result<(), NarcError> {
            if order.len() >= MAX_DIRS {
                return Err(NarcError::Build("more than 4096 directories".into()));
            }
            let my = order.len();
            order.push(node);
            parents.push(parent);
            child_ids.push(Vec::new());
            for (_, child) in entries_in_order(node, sorted) {
                if let Node::Dir(sub) = child {
                    let id = ROOT_DIR_ID + order.len() as u16;
                    child_ids[my].push(id);
                    visit(
                        sub,
                        ROOT_DIR_ID + my as u16,
                        sorted,
                        order,
                        parents,
                        child_ids,
                    )?;
                }
            }
            Ok(())
        }
        visit(
            &self.root,
            0,
            self.sorted,
            &mut order,
            &mut parents,
            &mut child_ids,
        )?;

        let mut dirs = Vec::with_capacity(order.len());
        let mut files: Vec<&[u8]> = Vec::new();
        for (index, node) in order.iter().enumerate() {
            let first = u16::try_from(files.len())
                .ok()
                .filter(|&n| (n as usize) < MAX_FILES || node.entries.is_empty())
                .ok_or_else(|| NarcError::Build("more than 0xF000 files".into()))?;
            let mut entries = Vec::new();
            let mut subdirs = child_ids[index].iter();
            for (name, child) in entries_in_order(node, self.sorted) {
                match child {
                    Node::File(data) => {
                        files.push(data);
                        entries.push(FntEntry {
                            name: name.clone(),
                            kind: FntEntryKind::File,
                        });
                    }
                    Node::Dir(_) => {
                        let id = *subdirs.next().ok_or_else(|| {
                            NarcError::Build("directory numbering mismatch".into())
                        })?;
                        entries.push(FntEntry {
                            name: name.clone(),
                            kind: FntEntryKind::Directory(id),
                        });
                    }
                }
            }
            dirs.push(FntDir {
                entry_start: 0,
                first_file_id: first,
                parent: if index == 0 {
                    order.len() as u16
                } else {
                    parents[index]
                },
                entries,
            });
        }
        let mut fnt = Fnt { dirs };
        // Store canonical entry_start values.
        let bytes = fnt.to_bytes()?;
        fnt = Fnt::parse(&bytes)?;
        self.layout.assemble(VERSION_1_0, &fnt, &files)
    }
}

fn entries_in_order(node: &DirNode, sorted: bool) -> Vec<&(Vec<u8>, Node)> {
    let mut v: Vec<&(Vec<u8>, Node)> = node.entries.iter().collect();
    if sorted {
        v.sort_by(|a, b| a.0.cmp(&b.0));
    }
    v
}

fn write_file(dest: &Path, data: &[u8]) -> Result<(), NarcError> {
    let io = |path: &Path| {
        let path = path.to_path_buf();
        move |source| NarcError::Io { path, source }
    };
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(io(parent))?;
    }
    std::fs::write(dest, data).map_err(io(dest))
}
