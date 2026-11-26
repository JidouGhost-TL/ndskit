//! Glyph image pixels: one continuous MSB-first bitstream per glyph, `bpp` bits per pixel,
//! row-major with no row padding (corpus-derived; consistent with the documented
//! `cellSize = (cellWidth * cellHeight * bpp + 7) / 8`).
//!
//! 1, 2 and 4 bpp go through `formatkit-pixel`'s flat stream unpackers (MSB-first bit
//! order, high-nibble-first); the other depths use `formatkit-core`'s MSB bit cursor.
#[allow(unused_imports)]
use crate::prelude::*;
use formatkit_core::{Error, MsbBitCursor, MsbBitWriter, Result};
use formatkit_pixel::{
    pack_1bpp_into, pack_2bpp_into, pack_4bpp_into, unpack_1bpp_into, unpack_2bpp_into,
    unpack_4bpp_into, BitOrder, IndexPolicy, NibbleOrder,
};

/// Unpack `count` pixels; `None` if `bytes` is too short.
pub(crate) fn unpack(bytes: &[u8], count: usize, bpp: u8) -> Option<Vec<u8>> {
    let mut out = vec![0u8; count];
    match bpp {
        1 => unpack_1bpp_into(bytes, BitOrder::MsbFirst, &mut out).ok()?,
        2 => unpack_2bpp_into(bytes, BitOrder::MsbFirst, &mut out).ok()?,
        4 => unpack_4bpp_into(bytes, NibbleOrder::HighFirst, &mut out).ok()?,
        8 => out.copy_from_slice(bytes.get(..count)?),
        3 | 5 | 6 | 7 => {
            let mut cur = MsbBitCursor::new(bytes);
            for px in out.iter_mut() {
                *px = cur.read(bpp as u32)? as u8;
            }
        }
        _ => return None,
    }
    Some(out)
}

/// Pack pixel values into exactly `size` bytes (trailing bits zero).
pub(crate) fn pack(values: &[u8], bpp: u8, size: usize) -> Result<Vec<u8>> {
    let max = if bpp >= 8 {
        255
    } else {
        (1u16 << bpp) as u8 - 1
    };
    if let Some(&v) = values.iter().find(|&&v| v > max) {
        return Err(Error::InvalidField {
            what: "glyph pixel value",
            value: v as u64,
        });
    }
    let mut out = vec![0u8; size];
    let bad = |_| Error::Malformed("glyph pixel packing failed".into());
    match bpp {
        1 => pack_1bpp_into(values, BitOrder::MsbFirst, IndexPolicy::Reject, &mut out)
            .map_err(bad)?,
        2 => pack_2bpp_into(values, BitOrder::MsbFirst, IndexPolicy::Reject, &mut out)
            .map_err(bad)?,
        4 => pack_4bpp_into(
            values,
            NibbleOrder::HighFirst,
            IndexPolicy::Reject,
            &mut out,
        )
        .map_err(bad)?,
        8 => out
            .get_mut(..values.len())
            .ok_or_else(|| Error::Malformed("glyph larger than cell".into()))?
            .copy_from_slice(values),
        _ => {
            let mut w = MsbBitWriter::with_capacity(size);
            for &v in values {
                w.write_bits(v as u32, bpp as u32)?;
            }
            w.align_zero();
            let bytes = w.finish();
            out.get_mut(..bytes.len())
                .ok_or_else(|| Error::Malformed("glyph larger than cell".into()))?
                .copy_from_slice(&bytes);
        }
    }
    Ok(out)
}
