//! Name-headed textures (`.tx`): one engine's GX texture files, led by the texture's own
//! name instead of a signature (so their first four bytes are whatever the name starts
//! with).
//!
//! Typed from the engine's texture loader in our decompiles: it reads the whole file,
//! copies the first 0x64 bytes into the texture record, uploads `texel_bytes` texels from
//! 0x64 and then, when `palette_bytes` is non-zero and the format is not direct color
//! (7), `palette_bytes` of palette after them. It derives the GX size codes from
//! `width` and `height` itself and writes the VRAM slots it allocated over 0x5C–0x63;
//! format 7 files leave `palette_bytes` unset (fill bytes) and store no palette.
//! Fields the loader does not read are kept opaque.
//!
//! ```text
//! 0x00 name[0x40]   NUL-terminated, then fill (usually 0xCC)
//! 0x40 u16 gx_format  0x42 u16 width  0x44 u16 height
//! 0x46 u16 source_width  0x48 u16 source_height  0x4A u8 s_size  0x4B u8 t_size
//! 0x4C u32 param  0x50 u32 field50  0x54 u32 texel_bytes  0x58 u32 palette_bytes
//! 0x5C runtime[8]  (VRAM slots at run time; fill bytes in the files)
//! 0x64 texels (width x height, linear rows), then the palette (BGR555)
//! ```
//!
//! The parser requires a printable name, a GX format with linear texels (1–4, 6, 7),
//! `texel_bytes` equal to `width x height` at that format's depth, and the texels and
//! palette to end the file.
#[allow(unused_imports)]
use crate::prelude::*;

use formatkit_core::Image;

use crate::error::{field, Error, Result};
use crate::rd::Rd;
use crate::texel::{decode_gx, gx_bits, gx_name, words};

/// Header length.
pub const HEADER_LEN: usize = 0x64;
/// Length of the name field.
pub const NAME_LEN: usize = 0x40;
/// The direct-color GX format, stored without a palette.
pub const DIRECT: u16 = 7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameTexture {
    /// The name field as stored (name, NUL, fill).
    pub name_field: Vec<u8>,
    pub gx_format: u16,
    pub width: u16,
    pub height: u16,
    pub source_width: u16,
    pub source_height: u16,
    pub s_size: u8,
    pub t_size: u8,
    pub param: u32,
    pub field50: u32,
    /// `palette_bytes` as stored (fill bytes in direct-color files).
    pub palette_bytes: u32,
    pub runtime: [u8; 8],
    pub texels: Vec<u8>,
    pub palette: Vec<u8>,
}

impl NameTexture {
    pub fn parse(d: &[u8]) -> Result<Self> {
        if d.len() < HEADER_LEN {
            return Err(Error::BadMagic);
        }
        let name_field = &d[..NAME_LEN];
        let n = name_field
            .iter()
            .position(|&b| b == 0)
            .ok_or(Error::BadMagic)?;
        if n == 0
            || name_field[0] == b' '
            || !name_field[..n].iter().all(|b| (0x20..0x7F).contains(b))
        {
            return Err(Error::BadMagic);
        }
        let mut r = Rd::at(d, NAME_LEN, "name-headed texture header");
        let gx_format = r.u16()?;
        let width = r.u16()?;
        let height = r.u16()?;
        let source_width = r.u16()?;
        let source_height = r.u16()?;
        let s_size = r.u8()?;
        let t_size = r.u8()?;
        let param = r.u32()?;
        let field50 = r.u32()?;
        let texel_bytes = r.u32()? as usize;
        let palette_bytes = r.u32()?;
        let runtime: [u8; 8] = r.take(8)?.try_into().unwrap();
        let bits = u8::try_from(gx_format)
            .ok()
            .filter(|&f| f != 5)
            .and_then(gx_bits)
            .ok_or_else(|| field("name-headed texture format", gx_format))?;
        if texel_bytes != width as usize * height as usize * bits / 8 {
            return Err(field("name-headed texture texel bytes", texel_bytes as u64));
        }
        let pal_len = if gx_format == DIRECT {
            0
        } else {
            palette_bytes as usize
        };
        let texels = r.take(texel_bytes)?.to_vec();
        let palette = r.take(pal_len)?.to_vec();
        r.end()?;
        Ok(Self {
            name_field: name_field.to_vec(),
            gx_format,
            width,
            height,
            source_width,
            source_height,
            s_size,
            t_size,
            param,
            field50,
            palette_bytes,
            runtime,
            texels,
            palette,
        })
    }

    /// The name, without its NUL and fill.
    pub fn name(&self) -> &[u8] {
        let n = self
            .name_field
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(self.name_field.len());
        &self.name_field[..n]
    }

    pub fn format_name(&self) -> &'static str {
        gx_name(self.gx_format as u8)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        if self.name_field.len() != NAME_LEN {
            return Err(field("name field length", self.name_field.len() as u64));
        }
        if self.gx_format == DIRECT && !self.palette.is_empty() {
            return Err(field(
                "direct-color palette bytes",
                self.palette.len() as u64,
            ));
        }
        if self.gx_format != DIRECT && self.palette.len() != self.palette_bytes as usize {
            return Err(field("palette length", self.palette.len() as u64));
        }
        let mut v = Vec::with_capacity(HEADER_LEN + self.texels.len() + self.palette.len());
        v.extend_from_slice(&self.name_field);
        for h in [
            self.gx_format,
            self.width,
            self.height,
            self.source_width,
            self.source_height,
        ] {
            v.extend_from_slice(&h.to_le_bytes());
        }
        v.push(self.s_size);
        v.push(self.t_size);
        for w in [
            self.param,
            self.field50,
            self.texels.len() as u32,
            self.palette_bytes,
        ] {
            v.extend_from_slice(&w.to_le_bytes());
        }
        v.extend_from_slice(&self.runtime);
        v.extend_from_slice(&self.texels);
        v.extend_from_slice(&self.palette);
        Ok(v)
    }

    /// The texture as RGBA (palette index 0 drawn opaque).
    pub fn to_image(&self) -> Result<Image> {
        let (w, h) = (self.width as usize, self.height as usize);
        decode_gx(
            self.gx_format as u8,
            w,
            h,
            w,
            &self.texels,
            &words(&self.palette),
            false,
        )
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    fn file(fmt: u16, w: u16, h: u16, tex: usize, pal: &[u8], pal_field: u32) -> Vec<u8> {
        let mut d = b"SAMPLE\0".to_vec();
        d.resize(NAME_LEN, 0xCC);
        for x in [fmt, w, h, w, h] {
            d.extend_from_slice(&x.to_le_bytes());
        }
        d.extend_from_slice(&[1, 1]);
        for x in [0xC000_0000u32, 0, tex as u32, pal_field] {
            d.extend_from_slice(&x.to_le_bytes());
        }
        d.extend_from_slice(&[0xCC; 8]);
        d.extend((0..tex).map(|i| i as u8));
        d.extend_from_slice(pal);
        d
    }

    #[test]
    fn round_trips_and_decodes() {
        let d = file(3, 16, 16, 128, &[0xFF, 0x7F, 0, 0], 4);
        let t = NameTexture::parse(&d).unwrap();
        assert_eq!(t.name(), b"SAMPLE");
        assert_eq!(t.to_bytes().unwrap(), d);
        assert_eq!(t.to_image().unwrap().width, 16);
        // Direct color: the palette field is fill and no palette is stored.
        let d = file(7, 8, 8, 128, &[], 0xCCCC_CCCC);
        let t = NameTexture::parse(&d).unwrap();
        assert!(t.palette.is_empty());
        assert_eq!(t.to_bytes().unwrap(), d);
    }

    #[test]
    fn rejects_other_layouts() {
        let mut d = file(3, 16, 16, 128, &[0; 4], 4);
        d.push(0);
        assert!(NameTexture::parse(&d).is_err());
        assert!(NameTexture::parse(&file(3, 16, 16, 100, &[], 0)).is_err());
        assert!(NameTexture::parse(&file(5, 16, 16, 64, &[], 0)).is_err());
        let mut d = file(3, 16, 16, 128, &[], 0);
        d[..NAME_LEN].fill(0x41);
        assert!(NameTexture::parse(&d).is_err());
    }
}
