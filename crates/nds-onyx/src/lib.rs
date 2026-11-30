//! Resource objects of the Onyx engine: the serialized object files its titles store one
//! per ROM file under `3d/palette/`, `3d/texture/`, `3d/geometry/`, `3d/mesh/`, ...
//!
//! Every file is one object: a four-character type code stored as a little-endian `u32`
//! (so it reads reversed: `TTLP` for a palette), then the fields that type's reader
//! pulls from the stream, in order, with no alignment and no size header. The engine
//! keeps a table of `{read, create, &type code}` records; its loader reads the code,
//! finds the record and calls `read` on a memory stream whose methods read 1, 2 or 4
//! bytes, or a byte run, at the cursor. Names are a `u32` length then that many bytes
//! (no terminator; the reader copies them into a 256-byte buffer, so at most 255), and
//! name other objects by ROM path; an empty name is a null reference.
//!
//! The layouts below come from the engine's own readers, compared across its versions;
//! fields a version adds are modelled as layout variants chosen by which one consumes
//! the file exactly.
//!
//! | code | object | fields |
//! |------|--------|--------|
//! | `TTLP` | [`Palette`] | `u32 n`, `n` bytes of BGR555 colors, [`u16`] (later layout) |
//! | `ITLP` | [`PaletteIndex`] | `u32 n`, `n` bytes of 4×4 palette-index data |
//! | `LXET` | [`Texels`] | texel bytes (two layouts), `u32 format`, `u16 width`, `u16 height`, palette-index name (4×4, later layout) or palette name (other formats, later layout) |
//! | `TXET` | [`Texture`] | texel name, palette name, [third name], `u32` TEXIMAGE_PARAM flags |
//! | `MOEG` | [`Geometry`] | `u32 n`, `n` bytes of geometry-engine display list |
//! | `HSEM` | [`Mesh`] | part count (`u8` or `u32`), per part: geometry (a name, or in a later layout a `u32` mode then a key or inline geometry), texture (a texture object, a texel and a palette name, or a texel name alone), `u32` flags, four `u16` colors, a further name |
//!
//! [`sprite`] reads the 2D objects through the same stream: `JBOA` sprite animations
//! ([`sprite::Aobj`]), `SLBT` tile banks ([`sprite::Tbls`]) and `" PMB"` bitmaps
//! ([`sprite::Bmp`]).
//!
//! [`scene`] reads `SE3B` scene files, which use a NITRO-style header and a chained block
//! list instead. [`render`] decodes texels to RGBA and [`gltf`] interprets display lists
//! into glTF binaries.
//!
//! Every parser is strict (the object must end exactly at the end of the file) and every
//! `to_bytes()` reproduces its input byte for byte.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(all(test, not(feature = "std")))]
extern crate std;

/// `alloc` names the `std` prelude would otherwise provide.
#[allow(unused_imports)]
mod prelude {
    #[cfg(not(feature = "std"))]
    pub(crate) use crate::float::FloatExt;
    pub(crate) use alloc::borrow::ToOwned;
    pub(crate) use alloc::boxed::Box;
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
}
#[allow(unused_imports)]
use prelude::*;

mod float;

use core::fmt;

pub mod catalog;
pub mod gltf;
pub mod json;
pub mod render;
pub mod scene;
pub mod sprite;

/// Errors from parsing an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The file ended inside a field.
    Truncated {
        what: &'static str,
        offset: usize,
        need: usize,
    },
    /// A field holds a value the reader cannot accept.
    Invalid {
        what: &'static str,
        offset: usize,
        value: u64,
    },
    /// The first word is not a known type code.
    Signature([u8; 4]),
    /// No layout of the type consumes the file exactly.
    Layout(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { what, offset, need } => {
                write!(f, "{what} at 0x{offset:x}: file ends ({need} bytes needed)")
            }
            Self::Invalid {
                what,
                offset,
                value,
            } => write!(f, "{what} at 0x{offset:x}: invalid value 0x{value:x}"),
            Self::Signature(s) => write!(f, "unknown type code {:02x?}", s),
            Self::Layout(e) => write!(f, "{e}"),
        }
    }
}

impl core::error::Error for Error {}

pub type Result<T> = core::result::Result<T, Error>;

/// Longest name the engine's readers accept (a 256-byte buffer with a terminator).
pub const MAX_NAME: usize = 255;

/// Type codes as stored (the first four bytes of the file).
pub const PALETTE: [u8; 4] = *b"TTLP";
pub const PALETTE_INDEX: [u8; 4] = *b"ITLP";
pub const TEXELS: [u8; 4] = *b"LXET";
pub const TEXTURE: [u8; 4] = *b"TXET";
pub const GEOMETRY: [u8; 4] = *b"MOEG";
pub const MESH: [u8; 4] = *b"HSEM";

/// All object type codes this crate reads.
pub const SIGNATURES: [[u8; 4]; 6] = [PALETTE, PALETTE_INDEX, TEXELS, TEXTURE, GEOMETRY, MESH];

/// Stream reader with the engine's field reads.
pub(crate) struct Rd<'a> {
    d: &'a [u8],
    pub(crate) o: usize,
}

impl<'a> Rd<'a> {
    pub(crate) fn new(d: &'a [u8], o: usize) -> Self {
        Self { d, o }
    }
    pub(crate) fn bytes(&mut self, n: usize, what: &'static str) -> Result<&'a [u8]> {
        let end = self.o.checked_add(n).filter(|&e| e <= self.d.len());
        let Some(end) = end else {
            return Err(Error::Truncated {
                what,
                offset: self.o,
                need: n,
            });
        };
        let b = &self.d[self.o..end];
        self.o = end;
        Ok(b)
    }
    pub(crate) fn u8(&mut self, what: &'static str) -> Result<u8> {
        Ok(self.bytes(1, what)?[0])
    }
    pub(crate) fn u16(&mut self, what: &'static str) -> Result<u16> {
        let b = self.bytes(2, what)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    pub(crate) fn u32(&mut self, what: &'static str) -> Result<u32> {
        let b = self.bytes(4, what)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// `u32 n` then `n` bytes.
    pub(crate) fn blob(&mut self, what: &'static str) -> Result<Vec<u8>> {
        let n = self.u32(what)? as usize;
        Ok(self.bytes(n, what)?.to_vec())
    }
    pub(crate) fn name(&mut self, what: &'static str) -> Result<Name> {
        let at = self.o;
        let n = self.u32(what)? as usize;
        if n > MAX_NAME {
            return Err(Error::Invalid {
                what,
                offset: at,
                value: n as u64,
            });
        }
        Ok(Name(self.bytes(n, what)?.to_vec()))
    }
    pub(crate) fn rest(&self) -> usize {
        self.d.len() - self.o
    }
    pub(crate) fn end(&self, what: &str) -> Result<()> {
        if self.o == self.d.len() {
            Ok(())
        } else {
            Err(Error::Layout(format!(
                "{what}: {} bytes left after the last field",
                self.d.len() - self.o
            )))
        }
    }
}

/// Stream writer, the inverse of [`Rd`].
#[derive(Default)]
pub(crate) struct Wr(pub(crate) Vec<u8>);

impl Wr {
    pub(crate) fn tag(sig: [u8; 4]) -> Self {
        Self(sig.to_vec())
    }
    pub(crate) fn u8(&mut self, v: u8) {
        self.0.push(v)
    }
    pub(crate) fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes())
    }
    pub(crate) fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes())
    }
    pub(crate) fn bytes(&mut self, b: &[u8]) {
        self.0.extend_from_slice(b)
    }
    pub(crate) fn blob(&mut self, b: &[u8]) {
        self.u32(b.len() as u32);
        self.bytes(b);
    }
    pub(crate) fn name(&mut self, n: &Name) {
        self.blob(&n.0);
    }
}

/// A name field: the bytes as stored (empty for a null reference).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Name(pub Vec<u8>);

impl Name {
    pub fn is_null(&self) -> bool {
        self.0.is_empty()
    }
    /// The stored text (lossy UTF-8).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0).into_owned()
    }
    /// The ROM path this name refers to: `/`-separated (some versions store `\`), with a
    /// leading `/`. `None` for a null reference.
    pub fn rom_path(&self) -> Option<String> {
        if self.is_null() {
            return None;
        }
        let t = self.text().replace('\\', "/");
        Some(if t.starts_with('/') {
            t
        } else {
            format!("/{t}")
        })
    }
}

// ------------------------------------------------------------------ palette

/// `TTLP`: BGR555 colors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    /// The color bytes as stored (`u32 n`, then `n` bytes).
    pub data: Vec<u8>,
    /// A `u16` that the later layout reads after the colors (its reader registers the
    /// palette in a global table when the value is nonzero).
    pub extra: Option<u16>,
    /// Bytes after the colors that the reader never consumes (its version reads the
    /// colors alone and stops); kept as stored. Empty in the other layouts.
    pub unread: Vec<u8>,
}

impl Palette {
    /// The colors, two bytes each (a trailing odd byte is ignored).
    pub fn colors(&self) -> Vec<u16> {
        self.data
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect()
    }
}

/// `ITLP`: palette-index data for 4×4-compressed texels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteIndex {
    pub data: Vec<u8>,
}

// ------------------------------------------------------------------ texels

/// How an `LXET` file stores its texel bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TexelData {
    /// `u32 n`, `n` bytes: the texels, or (in some versions) a tagged LZ77 stream of
    /// them; [`Texels::texels`] tells the two apart by size.
    Plain(Vec<u8>),
    /// `u32 size`, `u32 compressed`, `u32 n`, `n` bytes: the texels (`compressed` 0,
    /// `n == size`) or a tagged LZ77 stream that expands to `size` bytes (`compressed`
    /// 1).
    Flagged {
        size: u32,
        compressed: u32,
        data: Vec<u8>,
    },
}

/// `LXET`: one texture's texels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Texels {
    pub data: TexelData,
    /// TEXIMAGE_PARAM texture format (1 A3I5, 2 4-color, 3 16-color, 4 256-color, 5 4×4
    /// compressed, 6 A5I3, 7 direct color).
    pub format: u32,
    pub width: u16,
    pub height: u16,
    /// For 4×4-compressed texels, the `ITLP` palette-index object (later layout).
    pub index: Option<Name>,
    /// For the other formats, the `TTLP` palette object (null for direct color) that a
    /// later layout names after the size; meshes of that version name only the texels.
    pub palette: Option<Name>,
}

impl Texels {
    /// Bytes the texels occupy uncompressed.
    pub fn texel_size(&self) -> usize {
        let bits = nds_g3d::tex::TexFormat::from_code(self.format).bits_per_texel();
        self.width as usize * self.height as usize * bits / 8
    }

    /// Whether the stored texel bytes are a compressed stream.
    pub fn compressed(&self) -> bool {
        match &self.data {
            TexelData::Plain(d) => d.len() != self.texel_size(),
            TexelData::Flagged { compressed, .. } => *compressed != 0,
        }
    }

    /// The texel bytes, expanded when stored compressed.
    pub fn texels(&self) -> Result<Vec<u8>> {
        let (stored, want) = match &self.data {
            TexelData::Plain(d) => (d, self.texel_size()),
            TexelData::Flagged { size, data, .. } => (data, *size as usize),
        };
        if !self.compressed() {
            return Ok(stored.clone());
        }
        // The readers expand with the SDK's LZ77 routine (`MI_UncompressLZ8`, tag 0x10).
        if stored.first() != Some(&0x10) {
            return Err(Error::Invalid {
                what: "LXET: compressed texels tag",
                offset: 0,
                value: stored.first().copied().unwrap_or(0) as u64,
            });
        }
        let out = nds_compress::decode(stored, want.max(1) * 2)
            .map_err(|e| Error::Layout(format!("LXET: compressed texels: {e}")))?;
        if out.bytes.len() != want {
            return Err(Error::Invalid {
                what: "LXET: expanded texel size",
                offset: 0,
                value: out.bytes.len() as u64,
            });
        }
        Ok(out.bytes)
    }
}

// ------------------------------------------------------------------ texture

/// `TXET`: a texture object binding texels, a palette and sampling flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Texture {
    /// The `LXET` object.
    pub texel: Name,
    /// The `TTLP` object (null for direct-color texels).
    pub palette: Name,
    /// A third name the later layout reads after the palette.
    pub extra: Option<Name>,
    /// TEXIMAGE_PARAM bits the texture adds to its texels' format and size: repeat
    /// (16, 17), flip (18, 19), color 0 transparent (29), coordinate transform (30–31).
    pub param: u32,
}

// ------------------------------------------------------------------ geometry

/// `MOEG`: a geometry-engine display list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Geometry {
    pub display_list: Vec<u8>,
}

impl Geometry {
    pub fn commands(&self) -> Result<Vec<nds_g3d::gx::GeCmd>> {
        nds_g3d::gx::DisplayList::parse(&self.display_list, 8)
            .map(|d| d.commands())
            .map_err(|e| Error::Layout(format!("MOEG: display list: {e}")))
    }
}

// ------------------------------------------------------------------ mesh

/// Which `HSEM` layout a file uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeshLayout {
    /// `u8` part count; each part names its texels and palette directly.
    Inline,
    /// `u32` part count; each part names a `TXET` texture object.
    Referenced,
    /// `u8` part count; each part names only its texels, whose object names the palette
    /// ([`Texels::palette`]).
    TexelNamed,
    /// `u8` part count, `u32` mode 0: each part keys its geometry by a `u32`
    /// ([`MeshPart::geometry_key`]), then names texels and palette; the geometry objects
    /// may follow the parts ([`Mesh::embedded`]).
    Keyed,
    /// `u8` part count, `u32` mode 1: each part carries its geometry inline
    /// ([`MeshPart::display_list`]), then names texels and palette.
    Embedded,
}

/// The word the keyed and embedded layouts store after each inline geometry.
pub const GEOMETRY_END: u32 = 0x8585_8581;

/// A part's texture binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartTexture {
    Inline {
        texel: Name,
        palette: Name,
    },
    Object(Name),
    /// The `LXET` object alone ([`MeshLayout::TexelNamed`]).
    Texel(Name),
}

/// One `HSEM` part: a geometry drawn with one material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeshPart {
    /// The `MOEG` object.
    pub geometry: Name,
    pub texture: PartTexture,
    /// Flags read after the texture: TEXIMAGE_PARAM bits in the inline layout (as
    /// [`Texture::param`]); combined with the texture object's flags in the referenced
    /// layout.
    pub param: u32,
    /// Four `u16` values (BGR555 material colors).
    pub colors: [u16; 4],
    /// A further name the reader resolves after the colors.
    pub extra: Name,
    /// [`MeshLayout::Keyed`]: the geometry's key (the name is then null).
    pub geometry_key: Option<u32>,
    /// [`MeshLayout::Embedded`]: the part's `MOEG` display list, stored inline.
    pub display_list: Option<Vec<u8>>,
}

/// `HSEM`: a mesh of parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mesh {
    pub layout: MeshLayout,
    pub parts: Vec<MeshPart>,
    /// [`MeshLayout::Keyed`]: one `MOEG` display list per part stored after the parts
    /// (the reader loads them when it cannot resolve a key); empty when absent.
    pub embedded: Vec<Vec<u8>>,
}

// ------------------------------------------------------------------ object

/// One parsed object file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Object {
    Palette(Palette),
    PaletteIndex(PaletteIndex),
    Texels(Texels),
    Texture(Texture),
    Geometry(Geometry),
    Mesh(Mesh),
}

/// One candidate layout of a type.
type Layout<'f, T> = &'f dyn Fn(&mut Rd) -> Result<T>;

/// Try `layouts` in order; the first that ends exactly at the end of the file wins.
fn first_exact<T>(data: &[u8], what: &str, layouts: &[Layout<T>]) -> Result<T> {
    let mut errs = Vec::new();
    for l in layouts {
        let mut r = Rd::new(data, 4);
        match l(&mut r).and_then(|v| r.end(what).map(|_| v)) {
            Ok(v) => return Ok(v),
            Err(e) => errs.push(e.to_string()),
        }
    }
    Err(Error::Layout(format!("{what}: {}", errs.join("; "))))
}

fn palette(data: &[u8]) -> Result<Palette> {
    first_exact(
        data,
        "TTLP",
        &[
            &|r| {
                Ok(Palette {
                    data: r.blob("TTLP colors")?,
                    extra: None,
                    unread: Vec::new(),
                })
            },
            &|r| {
                let data = r.blob("TTLP colors")?;
                Ok(Palette {
                    data,
                    extra: Some(r.u16("TTLP u16")?),
                    unread: Vec::new(),
                })
            },
            // Last resort: more than the later layout's two bytes follow the colors.
            &|r| {
                let data = r.blob("TTLP colors")?;
                if r.rest() <= 2 {
                    return Err(Error::Layout("TTLP: no unread tail".into()));
                }
                let n = r.rest();
                Ok(Palette {
                    data,
                    extra: None,
                    unread: r.bytes(n, "TTLP tail")?.to_vec(),
                })
            },
        ],
    )
}

fn texels(data: &[u8]) -> Result<Texels> {
    let tail = |r: &mut Rd, data: TexelData| -> Result<Texels> {
        let format = r.u32("LXET format")?;
        if format == 0 || format > 7 {
            return Err(Error::Invalid {
                what: "LXET format",
                offset: r.o - 4,
                value: format as u64,
            });
        }
        let width = r.u16("LXET width")?;
        let height = r.u16("LXET height")?;
        let (index, palette) = match (format == 5, r.rest() > 0) {
            (true, true) => (Some(r.name("LXET palette index name")?), None),
            (false, true) => (None, Some(r.name("LXET palette name")?)),
            _ => (None, None),
        };
        Ok(Texels {
            data,
            format,
            width,
            height,
            index,
            palette,
        })
    };
    first_exact(
        data,
        "LXET",
        &[
            &|r| {
                let d = r.blob("LXET texels")?;
                tail(r, TexelData::Plain(d))
            },
            &|r| {
                let size = r.u32("LXET size")?;
                let at = r.o;
                let compressed = r.u32("LXET compressed")?;
                if compressed > 1 {
                    return Err(Error::Invalid {
                        what: "LXET compressed flag",
                        offset: at,
                        value: compressed as u64,
                    });
                }
                let d = r.blob("LXET texels")?;
                if compressed == 0 && d.len() != size as usize {
                    return Err(Error::Invalid {
                        what: "LXET stored size",
                        offset: at + 4,
                        value: d.len() as u64,
                    });
                }
                tail(
                    r,
                    TexelData::Flagged {
                        size,
                        compressed,
                        data: d,
                    },
                )
            },
        ],
    )
}

fn texture(data: &[u8]) -> Result<Texture> {
    first_exact(
        data,
        "TXET",
        &[
            &|r| {
                let texel = r.name("TXET texel name")?;
                let palette = r.name("TXET palette name")?;
                Ok(Texture {
                    texel,
                    palette,
                    extra: None,
                    param: r.u32("TXET flags")?,
                })
            },
            &|r| {
                let texel = r.name("TXET texel name")?;
                let palette = r.name("TXET palette name")?;
                let extra = Some(r.name("TXET third name")?);
                Ok(Texture {
                    texel,
                    palette,
                    extra,
                    param: r.u32("TXET flags")?,
                })
            },
        ],
    )
}

fn mesh(data: &[u8]) -> Result<Mesh> {
    fn tail(r: &mut Rd, geometry: Name, texture: PartTexture) -> Result<MeshPart> {
        let param = r.u32("HSEM flags")?;
        let mut colors = [0u16; 4];
        for c in &mut colors {
            *c = r.u16("HSEM color")?;
        }
        Ok(MeshPart {
            geometry,
            texture,
            param,
            colors,
            extra: r.name("HSEM name")?,
            geometry_key: None,
            display_list: None,
        })
    }
    /// `MOEG` tag, display list, [`GEOMETRY_END`].
    fn inline_geometry(r: &mut Rd) -> Result<Vec<u8>> {
        let at = r.o;
        let tag = r.bytes(4, "HSEM geometry tag")?;
        if tag != GEOMETRY {
            return Err(Error::Invalid {
                what: "HSEM geometry tag",
                offset: at,
                value: u32::from_le_bytes([tag[0], tag[1], tag[2], tag[3]]) as u64,
            });
        }
        let d = r.blob("HSEM geometry display list")?;
        let at = r.o;
        let end = r.u32("HSEM geometry end")?;
        if end != GEOMETRY_END {
            return Err(Error::Invalid {
                what: "HSEM geometry end",
                offset: at,
                value: end as u64,
            });
        }
        Ok(d)
    }
    fn keyed(r: &mut Rd, mode: u32) -> Result<Mesh> {
        let n = r.u8("HSEM part count")? as usize;
        let at = r.o;
        if r.u32("HSEM geometry mode")? != mode {
            return Err(Error::Invalid {
                what: "HSEM geometry mode",
                offset: at,
                value: mode as u64,
            });
        }
        let mut parts = Vec::with_capacity(n);
        for _ in 0..n {
            let (key, dl) = if mode == 0 {
                (Some(r.u32("HSEM geometry key")?), None)
            } else {
                (None, Some(inline_geometry(r)?))
            };
            let texel = r.name("HSEM texel name")?;
            let palette = r.name("HSEM palette name")?;
            let mut p = tail(r, Name::default(), PartTexture::Inline { texel, palette })?;
            p.geometry_key = key;
            p.display_list = dl;
            parts.push(p);
        }
        let mut embedded = Vec::new();
        if mode == 0 && r.rest() > 0 {
            for _ in 0..n {
                embedded.push(inline_geometry(r)?);
            }
        }
        Ok(Mesh {
            layout: if mode == 0 {
                MeshLayout::Keyed
            } else {
                MeshLayout::Embedded
            },
            parts,
            embedded,
        })
    }
    first_exact(
        data,
        "HSEM",
        &[
            &|r| {
                let at = r.o;
                let n = r.u32("HSEM part count")? as usize;
                // A part takes at least 24 bytes (three empty names, flags, colors).
                if n > r.rest() / 24 {
                    return Err(Error::Invalid {
                        what: "HSEM part count",
                        offset: at,
                        value: n as u64,
                    });
                }
                let mut parts = Vec::with_capacity(n);
                for _ in 0..n {
                    let g = r.name("HSEM geometry name")?;
                    let t = PartTexture::Object(r.name("HSEM texture name")?);
                    parts.push(tail(r, g, t)?);
                }
                Ok(Mesh {
                    layout: MeshLayout::Referenced,
                    parts,
                    embedded: Vec::new(),
                })
            },
            &|r| {
                let n = r.u8("HSEM part count")? as usize;
                let mut parts = Vec::with_capacity(n);
                for _ in 0..n {
                    let g = r.name("HSEM geometry name")?;
                    let texel = r.name("HSEM texel name")?;
                    let palette = r.name("HSEM palette name")?;
                    parts.push(tail(r, g, PartTexture::Inline { texel, palette })?);
                }
                Ok(Mesh {
                    layout: MeshLayout::Inline,
                    parts,
                    embedded: Vec::new(),
                })
            },
            &|r| {
                let n = r.u8("HSEM part count")? as usize;
                let mut parts = Vec::with_capacity(n);
                for _ in 0..n {
                    let g = r.name("HSEM geometry name")?;
                    let texel = r.name("HSEM texel name")?;
                    parts.push(tail(r, g, PartTexture::Texel(texel))?);
                }
                Ok(Mesh {
                    layout: MeshLayout::TexelNamed,
                    parts,
                    embedded: Vec::new(),
                })
            },
            &|r| keyed(r, 0),
            &|r| keyed(r, 1),
        ],
    )
}

impl Object {
    /// Parse one object file.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let sig: [u8; 4] =
            data.get(..4)
                .and_then(|s| s.try_into().ok())
                .ok_or(Error::Truncated {
                    what: "type code",
                    offset: 0,
                    need: 4,
                })?;
        Ok(match sig {
            PALETTE => Self::Palette(palette(data)?),
            PALETTE_INDEX => Self::PaletteIndex(first_exact(
                data,
                "ITLP",
                &[&|r| {
                    Ok(PaletteIndex {
                        data: r.blob("ITLP data")?,
                    })
                }],
            )?),
            TEXELS => Self::Texels(texels(data)?),
            TEXTURE => Self::Texture(texture(data)?),
            GEOMETRY => Self::Geometry(first_exact(
                data,
                "MOEG",
                &[&|r| {
                    Ok(Geometry {
                        display_list: r.blob("MOEG display list")?,
                    })
                }],
            )?),
            MESH => Self::Mesh(mesh(data)?),
            s => return Err(Error::Signature(s)),
        })
    }

    pub fn signature(&self) -> [u8; 4] {
        match self {
            Self::Palette(_) => PALETTE,
            Self::PaletteIndex(_) => PALETTE_INDEX,
            Self::Texels(_) => TEXELS,
            Self::Texture(_) => TEXTURE,
            Self::Geometry(_) => GEOMETRY,
            Self::Mesh(_) => MESH,
        }
    }

    /// The layout variant, for reports.
    pub fn layout(&self) -> &'static str {
        match self {
            Self::Palette(p) if p.extra.is_some() => "colors+u16",
            Self::Palette(p) if !p.unread.is_empty() => "colors+unread",
            Self::Texels(t) => match (&t.data, t.index.is_some(), t.palette.is_some()) {
                (TexelData::Plain(_), true, _) => "plain+index",
                (TexelData::Plain(_), _, true) => "plain+palette",
                (TexelData::Plain(_), ..) => "plain",
                (TexelData::Flagged { .. }, true, _) => "flagged+index",
                (TexelData::Flagged { .. }, _, true) => "flagged+palette",
                (TexelData::Flagged { .. }, ..) => "flagged",
            },
            Self::Texture(t) if t.extra.is_some() => "three-names",
            Self::Texture(_) => "two-names",
            Self::Mesh(m) => match m.layout {
                MeshLayout::Inline => "inline",
                MeshLayout::Referenced => "referenced",
                MeshLayout::TexelNamed => "texel-named",
                MeshLayout::Keyed if m.embedded.is_empty() => "keyed",
                MeshLayout::Keyed => "keyed+embedded",
                MeshLayout::Embedded => "embedded",
            },
            _ => "plain",
        }
    }

    /// The exact file bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Wr::tag(self.signature());
        match self {
            Self::Palette(p) => {
                w.blob(&p.data);
                if let Some(v) = p.extra {
                    w.u16(v);
                }
                w.bytes(&p.unread);
            }
            Self::PaletteIndex(p) => w.blob(&p.data),
            Self::Texels(t) => {
                match &t.data {
                    TexelData::Plain(d) => w.blob(d),
                    TexelData::Flagged {
                        size,
                        compressed,
                        data,
                    } => {
                        w.u32(*size);
                        w.u32(*compressed);
                        w.blob(data);
                    }
                }
                w.u32(t.format);
                w.u16(t.width);
                w.u16(t.height);
                if let Some(n) = t.index.as_ref().or(t.palette.as_ref()) {
                    w.name(n);
                }
            }
            Self::Texture(t) => {
                w.name(&t.texel);
                w.name(&t.palette);
                if let Some(n) = &t.extra {
                    w.name(n);
                }
                w.u32(t.param);
            }
            Self::Geometry(g) => w.blob(&g.display_list),
            Self::Mesh(m) => {
                match m.layout {
                    MeshLayout::Inline | MeshLayout::TexelNamed => w.u8(m.parts.len() as u8),
                    MeshLayout::Referenced => w.u32(m.parts.len() as u32),
                    MeshLayout::Keyed | MeshLayout::Embedded => {
                        w.u8(m.parts.len() as u8);
                        w.u32((m.layout == MeshLayout::Embedded) as u32);
                    }
                }
                let geometry = |w: &mut Wr, d: &[u8]| {
                    w.bytes(&GEOMETRY);
                    w.blob(d);
                    w.u32(GEOMETRY_END);
                };
                for p in &m.parts {
                    match (p.geometry_key, &p.display_list) {
                        (Some(k), _) => w.u32(k),
                        (None, Some(d)) => geometry(&mut w, d),
                        (None, None) => w.name(&p.geometry),
                    }
                    match &p.texture {
                        PartTexture::Inline { texel, palette } => {
                            w.name(texel);
                            w.name(palette);
                        }
                        PartTexture::Object(n) | PartTexture::Texel(n) => w.name(n),
                    }
                    w.u32(p.param);
                    for c in p.colors {
                        w.u16(c);
                    }
                    w.name(&p.extra);
                }
                for d in &m.embedded {
                    geometry(&mut w, d);
                }
            }
        }
        w.0
    }
}
