//! The `TEX0` block: texture and palette dictionaries plus the texel, 4×4-compressed,
//! palette-index and palette pools; decoding of every texture format to RGBA.
//!
//! Sources: G3D_BinaryFormat §3.2.2 (tables 3-20 to 3-25) and `res_struct.h`
//! (`NNSG3dResTex`, `NNSG3dResTexInfo`, `NNSG3dResTex4x4Info`, `NNSG3dResPlttInfo`,
//! `NNSG3dResDictTexData`, `NNSG3dResDictPlttData`, `NNSG3dTexImageParam`,
//! `NNSG3dTexImageParamEx`); NITRO Programming Manual §6.3.5.2 "Texture Formats"
//! (table 6-16, texel layouts 6.3.5.2.1.1–.7, palette index data and table 6-17 for 4×4
//! compression, figure 6-40 slot mapping) and `NITRO_4x4tex_manual`.
#[allow(unused_imports)]
use crate::prelude::*;
use crate::dict::ResDict;
use crate::{put16, put32, Error, Reader, Result};
use formatkit_core::Image;
use formatkit_pixel::{
    unpack_2bpp_into, unpack_4bpp_into, Alpha555Policy, BitOrder, NibbleOrder, Pixel16Format,
};

/// Texture formats (`TEXFMT`, TexImageParam bits 26–28).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TexFormat {
    None,
    A3I5,
    Pltt4,
    Pltt16,
    Pltt256,
    Comp4x4,
    A5I3,
    Direct,
}

impl TexFormat {
    pub fn from_code(c: u32) -> Self {
        match c & 7 {
            0 => Self::None,
            1 => Self::A3I5,
            2 => Self::Pltt4,
            3 => Self::Pltt16,
            4 => Self::Pltt256,
            5 => Self::Comp4x4,
            6 => Self::A5I3,
            _ => Self::Direct,
        }
    }

    /// Bits per texel in the texel pool (4×4: the 2-bit texel words only).
    pub fn bits_per_texel(self) -> usize {
        match self {
            Self::None => 0,
            Self::Pltt4 | Self::Comp4x4 => 2,
            Self::Pltt16 => 4,
            Self::A3I5 | Self::Pltt256 | Self::A5I3 => 8,
            Self::Direct => 16,
        }
    }

    /// Palette colors a texture can address (4×4: per block).
    pub fn palette_colors(self) -> usize {
        match self {
            Self::None | Self::Direct => 0,
            Self::Pltt4 | Self::Comp4x4 => 4,
            Self::Pltt16 => 16,
            Self::Pltt256 => 256,
            Self::A3I5 => 32,
            Self::A5I3 => 8,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::A3I5 => "a3i5",
            Self::Pltt4 => "pltt4",
            Self::Pltt16 => "pltt16",
            Self::Pltt256 => "pltt256",
            Self::Comp4x4 => "comp4x4",
            Self::A5I3 => "a5i3",
            Self::Direct => "direct",
        }
    }
}

/// A texture's dictionary data (`NNSG3dResDictTexData`) decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexParams {
    pub tex_image_param: u32,
    pub extra_param: u32,
}

impl TexParams {
    pub fn format(&self) -> TexFormat {
        TexFormat::from_code(self.tex_image_param >> 26)
    }
    pub fn width(&self) -> u32 {
        8 << ((self.tex_image_param >> 20) & 7)
    }
    pub fn height(&self) -> u32 {
        8 << ((self.tex_image_param >> 23) & 7)
    }
    /// Byte offset into the texel pool (texData, or tex4x4Data for 4×4 textures).
    pub fn offset(&self) -> usize {
        ((self.tex_image_param & 0xffff) as usize) << 3
    }
    /// Palette color 0 is transparent (TR bit 29).
    pub fn color0_transparent(&self) -> bool {
        self.tex_image_param & (1 << 29) != 0
    }
    /// Original width on the tool side.
    pub fn orig_width(&self) -> u32 {
        self.extra_param & 0x7ff
    }
    pub fn orig_height(&self) -> u32 {
        (self.extra_param >> 11) & 0x7ff
    }
    /// Texel bytes of the tool-side (original) size when it spans the full width and
    /// fewer rows than the texture (the rows a converter needs to store), else
    /// [`TexParams::data_size`].
    pub fn stored_size(&self) -> usize {
        let (ow, oh) = (self.orig_width(), self.orig_height());
        if ow == self.width() && oh > 0 && oh < self.height() {
            ow as usize * oh as usize * self.format().bits_per_texel() / 8
        } else {
            self.data_size()
        }
    }
    /// Texel pool bytes this texture occupies.
    pub fn data_size(&self) -> usize {
        (self.width() as usize * self.height() as usize * self.format().bits_per_texel()) / 8
    }
}

/// A palette's dictionary data (`NNSG3dResDictPlttData`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlttParams {
    /// Offset into plttData, `>> 3`.
    pub offset: u16,
    /// 1 for a 4-color palette.
    pub flag: u16,
}

impl PlttParams {
    pub fn byte_offset(&self) -> usize {
        (self.offset as usize) << 3
    }
}

/// The fixed fields of `NNSG3dResTexInfo`/`Tex4x4Info`/`PlttInfo` that are not offsets
/// or sizes (runtime VRAM keys and flags), kept for exact writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PoolInfo {
    pub vram_key: u32,
    pub flag: u16,
    pub dummy: u16,
    /// `ofsDict` is stored as 0 instead of the texture dictionary's offset (texInfo and
    /// tex4x4Info only). Corpus-derived: some converters leave one of the two unset; the
    /// dictionary is still the one after the block header.
    pub ofs_dict_zero: bool,
}

/// `NNS_G3D_RESPLTT_USEPLTT4`.
pub const RESPLTT_USEPLTT4: u16 = 0x8000;

/// Size of the fixed part of `NNSG3dResTex` (block header + three infos).
pub const TEX_HEADER_SIZE: usize = 60;

/// `TEX0`: textures, palettes and their data pools.
#[derive(Debug, Clone, PartialEq)]
pub struct TexSet {
    pub tex_info: PoolInfo,
    pub tex4x4_info: PoolInfo,
    pub pltt_info: PoolInfo,
    /// Texture name → [`TexParams`] (8-byte entries).
    pub dict_tex: ResDict,
    /// Palette name → [`PlttParams`] (4-byte entries).
    pub dict_pltt: ResDict,
    /// Texel data of all non-4×4 textures.
    pub tex_data: Vec<u8>,
    /// Texel words of 4×4-compressed textures.
    pub tex4x4_data: Vec<u8>,
    /// Palette-index data of 4×4-compressed textures (half the size of `tex4x4_data`).
    pub tex4x4_idx: Vec<u8>,
    pub pltt_data: Vec<u8>,
    /// Bytes before each region, in the order dictPltt, texData, tex4x4Data,
    /// tex4x4IdxData, plttData; then the bytes after plttData.
    pub gaps: [Vec<u8>; 6],
    /// Offsets stored for empty pools that differ from where a sequential write puts them
    /// (texData, tex4x4Data, tex4x4IdxData, plttData).
    pub empty_offsets: [Option<u32>; 4],
    /// The block `size` counts only the data pools (texel, 4×4 texel and index, palette
    /// bytes) instead of the whole block. Corpus-derived: one converter writes this; the
    /// block then runs to the end of the file. See [`TexSet::parse_pool_sized`].
    pub size_counts_pools: bool,
    /// The block `size` holds the file offset of the texel pool (the block's own file
    /// offset plus `texInfo.ofsTex`, i.e. the file header, offset table, block header and
    /// dictionaries) instead of the block's size; the block then runs to the end of the
    /// file. Holds the block's file offset, so a write stores the same value. A runtime
    /// loader in our decompiles reaches the block through the offset table and every
    /// pool through its own `ofs*` and `size*` fields, and never reads the block `size`.
    /// Corpus-derived: one converter writes this. See [`TexSet::parse_texel_sized`].
    pub size_to_texels: Option<u32>,
    /// `tex4x4Info.sizeTex` counts the 4×4 texel words and their palette-index data
    /// together (1.5 × the texel words) instead of the texel words alone; the index data
    /// still starts at `ofsTexPlttIdx`, right after the texel words. A runtime loader in
    /// our decompiles allocates and copies `sizeTex << 3` texel bytes and `sizeTex << 2`
    /// index bytes from the two offsets, so the copies run on into the following data
    /// while every texture addresses only its own words. Corpus-derived: one converter
    /// writes this.
    pub tex4x4_size_with_idx: bool,
    /// Where `plttInfo.ofsDict` points when the block holds no palette dictionary of its
    /// own (`dict_pltt` is then empty). Corpus-derived converter quirks.
    pub pltt_dict: PlttDictPlacement,
    /// Pools stored at the same offset and size as an earlier pool, as `(pool, earlier)`
    /// indices into (texData, tex4x4Data, tex4x4IdxData, plttData): one converter writes
    /// `texInfo` as a copy of `tex4x4Info`. The aliased pool holds a copy of the bytes;
    /// the writer stores the earlier pool's offset and writes the bytes once.
    pub aliases: Vec<(usize, usize)>,
    /// The last stored pool declares more bytes than the block holds (the converter
    /// rounded the size up and the file ends early): `(pool, declared bytes)`; the pool
    /// holds the bytes present, up to the block end.
    pub short_pool: Option<(usize, usize)>,
    /// Bytes of the palette dictionary's tail that the next region overwrites: one
    /// converter sizes the region offsets for 4-byte palette entries but stores 8-byte
    /// ones, so the last `4 × numEntry` dictionary bytes (the end of the last name) are
    /// the first bytes of the following pool. 0 normally.
    pub pltt_dict_overlap: usize,
    /// Set when every texture's (and palette's) stored offset field holds `texInfo.ofsTex`
    /// (the texel pool's offset in the block, in bytes) instead of an offset into the
    /// pool `>> 3`, and the documented reading runs past the pool: one converter (version
    /// 2.0 files, one texture per file) writes this. The data then starts at the pool
    /// start. Derived from the corpus: the declared pool sizes equal each texture's and
    /// palette's own size exactly.
    pub offset_base: Option<u16>,
}

/// How a block's stored `size` is read ([`TexSet`] fields).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SizeRule {
    /// The documented whole-block size.
    Block,
    /// [`TexSet::size_counts_pools`].
    Pools,
    /// [`TexSet::size_to_texels`], with the block's file offset.
    ToTexels(u32),
}

/// Placement of the palette dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlttDictPlacement {
    /// Its own dictionary after the texture dictionary (the documented layout).
    #[default]
    Own,
    /// `ofsDict` is 0: no palette dictionary.
    Unset,
    /// `ofsDict` names the texture dictionary: no palette dictionary of its own.
    SharedWithTextures,
}

impl TexSet {
    /// Parse the block (`data` starts at the `TEX0` header and is `size` bytes long).
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::parse_inner(data, SizeRule::Block)
    }

    /// Parse a block, stored at file offset `block_offset`, whose stored `size` is the
    /// file offset of its texel pool ([`TexSet::size_to_texels`]); `data` is the whole
    /// block, up to the end of the file.
    pub fn parse_texel_sized(data: &[u8], block_offset: u32) -> Result<Self> {
        Self::parse_inner(data, SizeRule::ToTexels(block_offset))
    }

    /// Parse a block whose stored `size` is the sum of its pool sizes
    /// ([`TexSet::size_counts_pools`]); `data` is the whole block, which must end exactly
    /// where its last pool (or gap) ends.
    pub fn parse_pool_sized(data: &[u8]) -> Result<Self> {
        Self::parse_inner(data, SizeRule::Pools)
    }

    fn pool_bytes(r: &Reader) -> Result<usize> {
        let tex = (r.u16(12)? as usize) << 3;
        let t4 = (r.u16(28)? as usize) << 3;
        let pl = (r.u16(48)? as usize) << 3;
        Ok(tex + t4 + t4 / 2 + pl)
    }

    fn parse_inner(data: &[u8], rule: SizeRule) -> Result<Self> {
        let r = Reader::new(data);
        if r.bytes(0, 4)? != b"TEX0" {
            return Err(Error::invalid("TEX0 kind", 0, r.u32(0)? as u64));
        }
        let stored = r.u32(4)? as usize;
        let ok = match rule {
            SizeRule::Block => stored == data.len(),
            SizeRule::Pools => stored == Self::pool_bytes(&r)? && stored != data.len(),
            SizeRule::ToTexels(at) => {
                let ofs_tex = r.u32(20)? as usize;
                ofs_tex >= TEX_HEADER_SIZE
                    && ofs_tex <= data.len()
                    && stored == at as usize + ofs_tex
                    && stored != data.len()
            }
        };
        let size = data.len();
        if !ok || size < TEX_HEADER_SIZE {
            return Err(Error::invalid("TEX0 size", 4, stored as u64));
        }
        let tex_info = PoolInfo {
            vram_key: r.u32(8)?,
            flag: r.u16(16)?,
            dummy: r.u16(18)?,
            ofs_dict_zero: r.u16(14)? == 0,
        };
        let size_tex = (r.u16(12)? as usize) << 3;
        let ofs_dict = r.u16(14)? as usize;
        let ofs_tex = r.u32(20)? as usize;
        let tex4x4_info = PoolInfo {
            vram_key: r.u32(24)?,
            flag: r.u16(32)?,
            dummy: r.u16(34)?,
            ofs_dict_zero: r.u16(30)? == 0,
        };
        let size_4x4 = (r.u16(28)? as usize) << 3;
        let ofs_4x4 = r.u32(36)? as usize;
        let ofs_idx = r.u32(40)? as usize;
        // [`TexSet::tex4x4_size_with_idx`]: the index data starts two thirds of the way
        // into the declared size (never the case for the documented layout, where it
        // starts after the whole declared size).
        let tex4x4_size_with_idx = size_4x4 > 0
            && size_4x4.is_multiple_of(3)
            && ofs_idx > ofs_4x4
            && ofs_idx - ofs_4x4 == size_4x4 / 3 * 2;
        let (len_4x4, len_idx) = if tex4x4_size_with_idx {
            (size_4x4 / 3 * 2, size_4x4 / 3)
        } else {
            (size_4x4, size_4x4 / 2)
        };
        let ofs_dict4 = r.u16(30)? as usize;
        let pltt_info = PoolInfo {
            vram_key: r.u32(44)?,
            flag: r.u16(50)?,
            dummy: r.u16(54)?,
            ofs_dict_zero: false,
        };
        let size_pltt = (r.u16(48)? as usize) << 3;
        let ofs_dict_pltt = r.u16(52)? as usize;
        let ofs_pltt = r.u32(56)? as usize;
        // Each is the dictionary offset, or 0 when the converter left it unset (not both).
        if ofs_dict != TEX_HEADER_SIZE && !(ofs_dict == 0 && ofs_dict4 == TEX_HEADER_SIZE) {
            return Err(Error::invalid("texInfo ofsDict", 14, ofs_dict as u64));
        }
        if ofs_dict4 != TEX_HEADER_SIZE && !(ofs_dict4 == 0 && ofs_dict == TEX_HEADER_SIZE) {
            return Err(Error::invalid("tex4x4Info ofsDict", 30, ofs_dict4 as u64));
        }
        let ofs_dict = TEX_HEADER_SIZE;
        let dict_tex = ResDict::parse_at(data, ofs_dict)?;
        let pltt_dict = match ofs_dict_pltt {
            0 => PlttDictPlacement::Unset,
            TEX_HEADER_SIZE => PlttDictPlacement::SharedWithTextures,
            _ => PlttDictPlacement::Own,
        };
        if dict_tex.size_unit != 8 {
            return Err(Error::invalid(
                "texture dictionary sizeUnit",
                ofs_dict,
                dict_tex.size_unit as u64,
            ));
        }
        let regions = [
            (ofs_dict_pltt, 0usize),
            (ofs_tex, size_tex),
            (ofs_4x4, len_4x4),
            (ofs_idx, len_idx),
            (ofs_pltt, size_pltt),
        ];
        let mut pos = ofs_dict + dict_tex.size();
        let mut gaps: [Vec<u8>; 6] = Default::default();
        let mut empty_offsets = [None; 4];
        let mut dict_pltt: Option<ResDict> = None;
        let mut pools: [Vec<u8>; 4] = Default::default();
        let mut aliases = Vec::new();
        let mut short_pool = None;
        let mut pltt_dict_overlap = 0usize;
        let mut last_region: Option<usize> = None;
        let last_stored = regions.iter().rposition(|r| r.1 > 0).unwrap_or(0);
        for (k, &(off, len)) in regions.iter().enumerate() {
            if k == 0 && pltt_dict != PlttDictPlacement::Own {
                continue;
            }
            if k > 0 && len > 0 {
                if let Some(j) = (1..k).find(|&j| regions[j] == (off, len)) {
                    pools[k - 1] = pools[j - 1].clone();
                    aliases.push((k - 1, j - 1));
                    continue;
                }
            }
            if k > 0 && len == 0 {
                if off != pos {
                    empty_offsets[k - 1] = Some(off as u32);
                }
                continue;
            }
            if off < pos {
                let over = pos - off;
                let d = dict_pltt.as_ref();
                let ok = k > 0
                    && pltt_dict_overlap == 0
                    && last_region == Some(0)
                    && gaps[0].is_empty()
                    && d.is_some_and(|d: &ResDict| {
                        d.size_unit > 4 && over == (d.size_unit as usize - 4) * d.len()
                    });
                if !ok {
                    return Err(Error::invalid("TEX0 region offset", 0, off as u64));
                }
                pltt_dict_overlap = over;
                pos = off;
            }
            last_region = Some(k);
            gaps[k] = r.bytes(pos, off - pos)?.to_vec();
            if k == 0 {
                // `NNSG3dResDictPlttData` is 4 bytes; a larger unit (a multiple of 4) is
                // read through its first 4 bytes, as the dictionary lookup steps by it.
                let d = ResDict::parse_at(data, off)?;
                pos = off + d.size();
                dict_pltt = Some(d);
            } else if k == last_stored && off < size && off + len > size {
                pools[k - 1] = r.bytes(off, size - off)?.to_vec();
                short_pool = Some((k - 1, len));
                pos = size;
            } else {
                pools[k - 1] = r.bytes(off, len)?.to_vec();
                pos = off + len;
            }
        }
        gaps[5] = r
            .bytes(
                pos,
                size.checked_sub(pos)
                    .ok_or(Error::invalid("TEX0 size", 4, size as u64))?,
            )?
            .to_vec();
        let [tex_data, tex4x4_data, tex4x4_idx, pltt_data] = pools;
        let dict_pltt = dict_pltt.unwrap_or_else(|| ResDict::new(4));
        let offset_base =
            Self::offset_base(&dict_tex, &dict_pltt, ofs_tex, &tex_data, &tex4x4_data);
        Ok(Self {
            tex_info,
            tex4x4_info,
            pltt_info,
            dict_tex,
            dict_pltt,
            tex_data,
            tex4x4_data,
            tex4x4_idx,
            pltt_data,
            gaps,
            empty_offsets,
            size_counts_pools: rule == SizeRule::Pools,
            tex4x4_size_with_idx,
            size_to_texels: match rule {
                SizeRule::ToTexels(at) => Some(at),
                _ => None,
            },
            pltt_dict,
            aliases,
            short_pool,
            pltt_dict_overlap,
            offset_base,
        })
    }

    /// [`TexSet::offset_base`] detection.
    fn offset_base(
        dict_tex: &ResDict,
        dict_pltt: &ResDict,
        ofs_tex: usize,
        tex: &[u8],
        tex4x4: &[u8],
    ) -> Option<u16> {
        let base = u16::try_from(ofs_tex).ok().filter(|&b| b != 0)?;
        if dict_tex.entries.is_empty() {
            return None;
        }
        let params: Vec<TexParams> = dict_tex
            .entries
            .iter()
            .map(|e| TexParams {
                tex_image_param: e.u32_at(0),
                extra_param: e.u32_at(4),
            })
            .collect();
        let all_base = params
            .iter()
            .all(|p| (p.tex_image_param & 0xffff) as u16 == base)
            && dict_pltt.entries.iter().all(|e| e.u16_at(0) == base);
        let pool = |p: &TexParams| {
            if p.format() == TexFormat::Comp4x4 {
                tex4x4.len()
            } else {
                tex.len()
            }
        };
        let overruns = params.iter().any(|p| p.offset() + p.data_size() > pool(p));
        let fits_at_start = params.iter().all(|p| p.stored_size() <= pool(p));
        (all_base && overruns && fits_at_start).then_some(base)
    }

    /// Append the block, header included.
    pub fn write(&self, out: &mut Vec<u8>) {
        let mut body = Vec::new();
        let base = TEX_HEADER_SIZE;
        self.dict_tex.write(&mut body);
        let ofs_dict_pltt = match self.pltt_dict {
            PlttDictPlacement::Own => {
                body.extend_from_slice(&self.gaps[0]);
                let o = base + body.len();
                self.dict_pltt.write(&mut body);
                body.truncate(body.len() - self.pltt_dict_overlap);
                o
            }
            PlttDictPlacement::Unset => 0,
            PlttDictPlacement::SharedWithTextures => base,
        };
        let pools = [
            &self.tex_data,
            &self.tex4x4_data,
            &self.tex4x4_idx,
            &self.pltt_data,
        ];
        let mut offs = [0u32; 4];
        for (k, p) in pools.iter().enumerate() {
            if p.is_empty() {
                offs[k] = self.empty_offsets[k].unwrap_or((base + body.len()) as u32);
                continue;
            }
            if let Some(&(_, j)) = self.aliases.iter().find(|a| a.0 == k) {
                offs[k] = offs[j];
                continue;
            }
            body.extend_from_slice(&self.gaps[k + 1]);
            offs[k] = (base + body.len()) as u32;
            body.extend_from_slice(p);
        }
        body.extend_from_slice(&self.gaps[5]);
        out.extend_from_slice(b"TEX0");
        let pools = self.tex_data.len()
            + self.tex4x4_data.len()
            + self.tex4x4_idx.len()
            + self.pltt_data.len();
        put32(
            out,
            if let Some(at) = self.size_to_texels {
                at as usize + offs[0] as usize
            } else if self.size_counts_pools {
                pools
            } else {
                base + body.len()
            } as u32,
        );
        put32(out, self.tex_info.vram_key);
        let units = |k: usize, len: usize| match self.short_pool {
            Some((p, declared)) if p == k => (declared >> 3) as u16,
            _ => (len >> 3) as u16,
        };
        put16(out, units(0, self.tex_data.len()));
        put16(
            out,
            if self.tex_info.ofs_dict_zero {
                0
            } else {
                base as u16
            },
        );
        put16(out, self.tex_info.flag);
        put16(out, self.tex_info.dummy);
        put32(out, offs[0]);
        put32(out, self.tex4x4_info.vram_key);
        put16(
            out,
            if self.tex4x4_size_with_idx {
                units(1, self.tex4x4_data.len() + self.tex4x4_idx.len())
            } else {
                units(1, self.tex4x4_data.len())
            },
        );
        put16(
            out,
            if self.tex4x4_info.ofs_dict_zero {
                0
            } else {
                base as u16
            },
        );
        put16(out, self.tex4x4_info.flag);
        put16(out, self.tex4x4_info.dummy);
        put32(out, offs[1]);
        put32(out, offs[2]);
        put32(out, self.pltt_info.vram_key);
        put16(out, units(3, self.pltt_data.len()));
        put16(out, self.pltt_info.flag);
        put16(out, ofs_dict_pltt as u16);
        put16(out, self.pltt_info.dummy);
        put32(out, offs[3]);
        out.extend_from_slice(&body);
    }

    /// Number of textures.
    pub fn num_textures(&self) -> usize {
        self.dict_tex.len()
    }

    /// Texture parameters by index.
    pub fn texture(&self, i: usize) -> Option<TexParams> {
        let e = self.dict_tex.entries.get(i)?;
        Some(TexParams {
            tex_image_param: e.u32_at(0),
            extra_param: e.u32_at(4),
        })
    }

    /// Palette parameters by index.
    pub fn palette(&self, i: usize) -> Option<PlttParams> {
        let e = self.dict_pltt.entries.get(i)?;
        Some(PlttParams {
            offset: e.u16_at(0),
            flag: e.u16_at(2),
        })
    }

    /// Texture index by name.
    pub fn texture_index(&self, name: &crate::ResName) -> Option<usize> {
        self.dict_tex
            .find(name)
            .or_else(|| self.dict_tex.index_of(name))
    }

    /// Palette index by name.
    pub fn palette_index(&self, name: &crate::ResName) -> Option<usize> {
        self.dict_pltt
            .find(name)
            .or_else(|| self.dict_pltt.index_of(name))
    }

    /// Bytes available to a palette: from its offset to the next palette start (or the
    /// pool end).
    pub fn palette_colors(&self, i: usize) -> &[u8] {
        let Some(p) = self.palette(i) else { return &[] };
        let start = p.byte_offset().min(self.pltt_data.len());
        let end = (0..self.dict_pltt.len())
            .filter_map(|k| self.palette(k))
            .map(|q| q.byte_offset())
            .filter(|&o| o > start)
            .min()
            .unwrap_or(self.pltt_data.len())
            .min(self.pltt_data.len());
        &self.pltt_data[start..end]
    }

    /// Decode texture `tex` with palette `pltt` (ignored for direct color) to RGBA.
    pub fn decode(&self, tex: usize, pltt: Option<usize>) -> Result<Decoded> {
        let pal_off = match pltt {
            Some(i) => Some(
                self.palette(i)
                    .ok_or(Error::invalid("palette index", 0, i as u64))?
                    .byte_offset(),
            ),
            None => None,
        };
        let pal_off = match self.offset_base {
            Some(_) => pal_off.map(|_| 0),
            None => pal_off,
        };
        self.decode_from(tex, &self.pltt_data, pal_off)
    }

    /// Decode texture `tex` with colors from outside the block (BGR555 bytes, from the
    /// start), for palette-format textures in a block that holds no palette.
    pub fn decode_with_colors(&self, tex: usize, colors: &[u8]) -> Result<Decoded> {
        self.decode_from(tex, colors, Some(0))
    }

    fn decode_from(&self, tex: usize, pltt: &[u8], pal_off: Option<usize>) -> Result<Decoded> {
        let mut p = self
            .texture(tex)
            .ok_or(Error::invalid("texture index", 0, tex as u64))?;
        if self.offset_base.is_some() {
            p.tex_image_param &= !0xffff;
            // Only the tool-side rows are stored: the rows past them decode from zero
            // texels and are counted as missing.
            let (tex, t4) = (self.tex_data.len(), self.tex4x4_data.len());
            let have = if p.format() == TexFormat::Comp4x4 {
                t4
            } else {
                tex
            };
            if have < p.data_size() {
                let pad = |v: &[u8]| {
                    let mut v = v.to_vec();
                    v.resize(v.len().max(p.data_size()), 0);
                    v
                };
                let short_texels = (p.data_size() - have) * 8 / p.format().bits_per_texel().max(1);
                let mut d = decode_texture(
                    p,
                    &pad(&self.tex_data),
                    &pad(&self.tex4x4_data),
                    &self.tex4x4_idx,
                    pltt,
                    pal_off,
                )?;
                d.missing_colors += short_texels;
                return Ok(d);
            }
        }
        decode_texture(
            p,
            &self.tex_data,
            &self.tex4x4_data,
            &self.tex4x4_idx,
            pltt,
            pal_off,
        )
    }

    /// Default palette for a texture when no material binds one (the pairing is not stored
    /// in `TEX0`): a palette named `<texture>_pl` (the converter's naming), then one with
    /// the texture's own name, then the palette sharing the longest name prefix with the
    /// texture (case-insensitive; the first on ties). `None` for direct-color textures or
    /// when there are no palettes.
    pub fn guess_palette(&self, tex: usize) -> Option<usize> {
        let p = self.texture(tex)?;
        if matches!(p.format(), TexFormat::Direct | TexFormat::None) {
            return None;
        }
        // Names are compared as bytes: they are not necessarily ASCII or UTF-8.
        let name = self.dict_tex.entries[tex].name;
        let name = name.bytes();
        let try_name =
            |b: &[u8]| crate::ResName::from_bytes(b).and_then(|n| self.palette_index(&n));
        let mut pl = name.to_vec();
        pl.extend_from_slice(b"_pl");
        pl.truncate(16);
        try_name(&pl).or_else(|| try_name(name)).or_else(|| {
            let common = |k: usize| {
                name.iter()
                    .zip(self.dict_pltt.entries[k].name.bytes())
                    .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
                    .count()
            };
            let mut best: Option<(usize, usize)> = None;
            for k in 0..self.dict_pltt.len() {
                let c = common(k);
                if best.is_none_or(|(_, bc)| c > bc) {
                    best = Some((k, c));
                }
            }
            best.map(|(k, _)| k)
        })
    }

    /// Texture/palette pairs to export: every pair bound by a material (`bindings` from
    /// [`crate::model::MaterialSet::bindings`] of any models), then every texture not
    /// bound that way with its [`TexSet::guess_palette`]. The flag is true for bound pairs.
    pub fn pairs(
        &self,
        bindings: &[(Option<crate::ResName>, Option<crate::ResName>)],
    ) -> Vec<(usize, Option<usize>, bool)> {
        let mut out: Vec<(usize, Option<usize>, bool)> = Vec::new();
        for (tn, pn) in bindings {
            let Some(ti) = tn.and_then(|n| self.texture_index(&n)) else {
                continue;
            };
            let direct = matches!(
                self.texture(ti).map(|p| p.format()),
                Some(TexFormat::Direct | TexFormat::None)
            );
            let pi = if direct {
                None
            } else {
                pn.and_then(|n| self.palette_index(&n))
                    .or_else(|| self.guess_palette(ti))
            };
            if !out.iter().any(|&(t, p, _)| t == ti && p == pi) {
                out.push((ti, pi, pn.is_some() || direct));
            }
        }
        for ti in 0..self.num_textures() {
            if !out.iter().any(|&(t, ..)| t == ti) {
                out.push((ti, self.guess_palette(ti), false));
            }
        }
        out
    }
}

/// A decoded texture.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub image: Image,
    /// Texels whose color lay outside the palette data (decoded as transparent black).
    pub missing_colors: usize,
    /// True when the image has texels with alpha below 255.
    pub has_alpha: bool,
    /// True when some alpha lies strictly between 0 and 255 (translucent formats).
    pub translucent: bool,
}

fn expand5(v: u32) -> u8 {
    ((v << 3) | (v >> 2)) as u8
}

fn expand6(v: u32) -> u8 {
    ((v << 2) | (v >> 4)) as u8
}

/// Decode one texture from raw pools. `pal_off` is the palette's byte offset into
/// `pltt` (required for palette formats).
pub fn decode_texture(
    p: TexParams,
    tex: &[u8],
    tex4x4: &[u8],
    idx4x4: &[u8],
    pltt: &[u8],
    pal_off: Option<usize>,
) -> Result<Decoded> {
    let (w, h) = (p.width() as usize, p.height() as usize);
    let n = w * h;
    let fmt = p.format();
    let mut rgba = vec![0u8; n * 4];
    let mut missing = 0usize;
    let pool = if fmt == TexFormat::Comp4x4 {
        tex4x4
    } else {
        tex
    };
    let off = p.offset();
    let need = p.data_size();
    let texels = pool.get(off..off + need).ok_or(Error::Truncated {
        what: "texel data",
        offset: off,
        need,
        have: pool.len().saturating_sub(off),
    })?;
    let color = |i: usize, missing: &mut usize| -> [u8; 4] {
        let base = pal_off.unwrap_or(0);
        match pltt.get(base + 2 * i..base + 2 * i + 2) {
            Some(b) => Pixel16Format::Bgr555(Alpha555Policy::Opaque)
                .decode(u16::from_le_bytes([b[0], b[1]])),
            None => {
                *missing += 1;
                [0, 0, 0, 0]
            }
        }
    };
    if fmt.palette_colors() > 0 && pal_off.is_none() {
        return Err(Error::invalid(
            "palette required",
            0,
            p.tex_image_param as u64,
        ));
    }
    let tr0 = p.color0_transparent();
    match fmt {
        TexFormat::None => {}
        TexFormat::Pltt4 | TexFormat::Pltt16 | TexFormat::Pltt256 => {
            let mut idx = vec![0u8; n];
            match fmt {
                TexFormat::Pltt4 => unpack_2bpp_into(texels, BitOrder::LsbFirst, &mut idx),
                TexFormat::Pltt16 => unpack_4bpp_into(texels, NibbleOrder::LowFirst, &mut idx),
                _ => {
                    idx.copy_from_slice(texels);
                    Ok(())
                }
            }
            .map_err(|_| Error::invalid("texel unpack", off, 0))?;
            for (i, &c) in idx.iter().enumerate() {
                let mut px = color(c as usize, &mut missing);
                if tr0 && c == 0 {
                    px[3] = 0;
                }
                rgba[i * 4..i * 4 + 4].copy_from_slice(&px);
            }
        }
        TexFormat::A3I5 | TexFormat::A5I3 => {
            for (i, &t) in texels.iter().enumerate() {
                let (ci, a5) = if fmt == TexFormat::A3I5 {
                    let a3 = (t >> 5) as u32;
                    ((t & 0x1f) as usize, (a3 << 2) + (a3 >> 1))
                } else {
                    ((t & 7) as usize, (t >> 3) as u32)
                };
                let mut px = color(ci, &mut missing);
                px[3] = expand5(a5);
                rgba[i * 4..i * 4 + 4].copy_from_slice(&px);
            }
        }
        TexFormat::Direct => {
            for i in 0..n {
                let c = u16::from_le_bytes([texels[2 * i], texels[2 * i + 1]]);
                rgba[i * 4..i * 4 + 4]
                    .copy_from_slice(&Pixel16Format::Bgr555(Alpha555Policy::TopBitAlpha).decode(c));
            }
        }
        TexFormat::Comp4x4 => {
            let base = pal_off.unwrap_or(0);
            let bw = w / 4;
            let ioff = off / 2;
            for b in 0..(w / 4) * (h / 4) {
                let word = u32::from_le_bytes(texels[4 * b..4 * b + 4].try_into().unwrap());
                let io = ioff + 2 * b;
                let pi = idx4x4
                    .get(io..io + 2)
                    .map(|x| u16::from_le_bytes([x[0], x[1]]))
                    .ok_or(Error::Truncated {
                        what: "4x4 palette index",
                        offset: io,
                        need: 2,
                        have: idx4x4.len().saturating_sub(io),
                    })?;
                let mode_a = pi & 0x8000 != 0;
                let pty = pi & 0x4000 != 0;
                let paddr = base + ((pi & 0x3fff) as usize) * 4;
                let raw = |k: usize, missing: &mut usize| -> Option<u16> {
                    match pltt.get(paddr + 2 * k..paddr + 2 * k + 2) {
                        Some(x) => Some(u16::from_le_bytes([x[0], x[1]])),
                        None => {
                            *missing += 1;
                            None
                        }
                    }
                };
                // table 6-17, computed in 6-bit precision per component
                let c6 = |c: u16, s: u32| (c as u32 >> s) & 0x1f;
                let mut pal = [[0u8; 4]; 4];
                let opaque = |r: u32, g: u32, b: u32| [expand6(r), expand6(g), expand6(b), 255];
                let p0 = raw(0, &mut missing);
                let p1 = raw(1, &mut missing);
                let dbl = |v: u32| if v == 0 { 0 } else { v * 2 + 1 };
                if !pty {
                    let cols = [
                        p0,
                        p1,
                        raw(2, &mut missing),
                        if mode_a { raw(3, &mut missing) } else { None },
                    ];
                    for k in 0..4 {
                        if k == 3 && !mode_a {
                            continue;
                        }
                        if let Some(c) = cols[k] {
                            pal[k] = opaque(dbl(c6(c, 0)), dbl(c6(c, 5)), dbl(c6(c, 10)));
                        }
                    }
                } else if let (Some(a), Some(bb)) = (p0, p1) {
                    let f = |s: u32| (c6(a, s), c6(bb, s));
                    let (r, g, bl) = (f(0), f(5), f(10));
                    pal[0] = opaque(r.0 * 2, g.0 * 2, bl.0 * 2);
                    pal[1] = opaque(r.1 * 2, g.1 * 2, bl.1 * 2);
                    if mode_a {
                        let m = |x: (u32, u32), wa: u32, wb: u32| (x.0 * wa + x.1 * wb) / 4;
                        pal[2] = opaque(m(r, 5, 3), m(g, 5, 3), m(bl, 5, 3));
                        pal[3] = opaque(m(r, 3, 5), m(g, 3, 5), m(bl, 3, 5));
                    } else {
                        pal[2] = opaque(r.0 + r.1, g.0 + g.1, bl.0 + bl.1);
                    }
                }
                let (bx, by) = ((b % bw) * 4, (b / bw) * 4);
                for ty in 0..4 {
                    for tx in 0..4 {
                        let ci = ((word >> (2 * (ty * 4 + tx))) & 3) as usize;
                        let o = ((by + ty) * w + bx + tx) * 4;
                        rgba[o..o + 4].copy_from_slice(&pal[ci]);
                    }
                }
            }
        }
    }
    let has_alpha = rgba.chunks_exact(4).any(|p| p[3] != 255);
    let translucent = rgba.chunks_exact(4).any(|p| p[3] != 255 && p[3] != 0);
    Ok(Decoded {
        image: Image {
            width: w as u32,
            height: h as u32,
            rgba,
        },
        missing_colors: missing,
        has_alpha,
        translucent,
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    fn params(fmt: u32, w: u32, h: u32, off: u32, tr: bool) -> TexParams {
        let s = (w / 8).trailing_zeros();
        let t = (h / 8).trailing_zeros();
        TexParams {
            tex_image_param: (fmt << 26) | (t << 23) | (s << 20) | (off >> 3) | ((tr as u32) << 29),
            extra_param: 0,
        }
    }

    #[test]
    fn pltt4_lsb_first_and_color0() {
        // 8x8, first byte 0b11_10_01_00 → texels 0,1,2,3
        let mut tex = vec![0u8; 16];
        tex[0] = 0b1110_0100;
        let pltt = [0x1f, 0x00, 0xe0, 0x03, 0x00, 0x7c, 0xff, 0x7f];
        let d = decode_texture(params(2, 8, 8, 0, true), &tex, &[], &[], &pltt, Some(0)).unwrap();
        let px = |i: usize| &d.image.rgba[i * 4..i * 4 + 4];
        assert_eq!(px(0)[3], 0);
        assert_eq!(px(1), &[0, 255, 0, 255]);
        assert_eq!(px(2), &[0, 0, 255, 255]);
        assert_eq!(px(3), &[255, 255, 255, 255]);
    }

    #[test]
    fn a3i5_alpha_expansion() {
        let tex: Vec<u8> = (0..64).map(|i| ((i % 8) << 5) as u8).collect();
        let pltt = [0xff, 0x7f];
        let d = decode_texture(params(1, 8, 8, 0, false), &tex, &[], &[], &pltt, Some(0)).unwrap();
        let alphas: Vec<u8> = (0..8).map(|i| d.image.rgba[i * 4 + 3]).collect();
        assert_eq!(alphas, [0, 4, 9, 13, 18, 22, 27, 31].map(expand5));
    }

    #[test]
    fn comp4x4_modes() {
        // one 8x8 texture = 4 blocks; block 0 uses mode A=0 PTY=1 (interpolated, color 3 transparent)
        let mut tex = vec![0u8; 16];
        tex[0..4].copy_from_slice(&0xE4E4_E4E4u32.to_le_bytes()); // rows: 0,1,2,3
        let idx = [0x00, 0x40, 0x00, 0x80, 0x00, 0xc0, 0x00, 0x00];
        let pltt = [0x1f, 0x00, 0x00, 0x7c, 0x00, 0x00, 0x00, 0x00];
        let d = decode_texture(params(5, 8, 8, 0, false), &[], &tex, &idx, &pltt, Some(0)).unwrap();
        let px = |x: usize, y: usize| d.image.rgba[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4].to_vec();
        assert_eq!(px(0, 0), vec![expand6(62), 0, 0, 255]);
        assert_eq!(px(1, 0), vec![0, 0, expand6(62), 255]);
        assert_eq!(px(2, 0), vec![expand6(31), 0, expand6(31), 255]);
        assert_eq!(px(3, 0)[3], 0);
    }

    #[test]
    fn direct_alpha_bit() {
        let tex = [0xff, 0x7f, 0xff, 0xff].repeat(32);
        let d = decode_texture(params(7, 8, 8, 0, false), &tex, &[], &[], &[], None).unwrap();
        assert_eq!(d.image.rgba[3], 0);
        assert_eq!(d.image.rgba[7], 255);
    }
}
