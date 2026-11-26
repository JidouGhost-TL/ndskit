//! Checksum primitives used by save containers.
//!
//! Each primitive is a pure function over the covered bytes; a [`Site`] binds one to an
//! explicit stored-field location and covered range inside a save image, which is how
//! every family codec declares its integrity checks. The arithmetic delegates to
//! `formatkit_core::checksum` (CRC-16 with a caller seed, CRC-32/ISO-HDLC with a zeroed
//! range, wrapping byte sums).
#[allow(unused_imports)]
use crate::prelude::*;

use core::ops::Range;

use formatkit_core::checksum::{sum_bytes_u32, sum_bytes_u8};
use formatkit_core::{bytes_at, Crc16Params, Crc32Params, Error, Result};

/// A checksum algorithm, including how its stored value is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    /// Two bytes: `u8 s` then `u8 !s`, where `s` is the wrapping byte sum of the covered
    /// range computed with the pair itself read as `(0x00, 0xFF)`. A writer zeroes the
    /// sum byte and sets the complement byte to `0xFF` before summing; because
    /// `s + !s == 0xFF`, the sum of the stored range is the same before and after.
    Sum8Pair,
    /// `u32` little-endian `1 + Σ bytes` (wrapping) over the covered range.
    OnePlusSum8,
    /// `u16` little-endian CRC-16/CCITT (polynomial `0x1021`, MSB-first, no final XOR)
    /// with the given initial value. `init = 0xFFFF` is CRC-16/CCITT-FALSE.
    Crc16Ccitt { init: u16 },
    /// `u32` little-endian CRC-32/ISO-HDLC (reflected `0xEDB88320`, init and final XOR
    /// `0xFFFFFFFF`). With `zero_field`, the stored field reads as zero while the covered
    /// range (which then contains it) is checksummed.
    Crc32Ieee { zero_field: bool },
}

impl Algorithm {
    /// Width of the stored field in bytes.
    pub fn width(self) -> usize {
        match self {
            Self::Sum8Pair | Self::Crc16Ccitt { .. } => 2,
            Self::OnePlusSum8 | Self::Crc32Ieee { .. } => 4,
        }
    }

    /// Stable label used in reports and field maps.
    pub fn label(self) -> String {
        match self {
            Self::Sum8Pair => "sum8-pair".into(),
            Self::OnePlusSum8 => "one-plus-sum8".into(),
            Self::Crc16Ccitt { init } => format!("crc16-ccitt(init=0x{init:04x})"),
            Self::Crc32Ieee { zero_field: true } => "crc32-ieee(zeroed-field)".into(),
            Self::Crc32Ieee { zero_field: false } => "crc32-ieee".into(),
        }
    }
}

/// Wrapping 8-bit sum of `bytes` with the two bytes at `pair` (relative to `bytes`) read
/// as `(0x00, 0xFF)`. A `pair` outside `bytes` contributes nothing.
pub fn sum8_pair(bytes: &[u8], pair: usize) -> u8 {
    let mut s = sum_bytes_u8(bytes, 0);
    if let Some(&a) = bytes.get(pair) {
        s = s.wrapping_sub(a);
    }
    if let Some(&b) = bytes.get(pair.wrapping_add(1)) {
        s = s.wrapping_sub(b).wrapping_add(0xFF);
    }
    s
}

/// `1 + Σ bytes`, wrapping at 32 bits.
pub fn one_plus_sum8(bytes: &[u8]) -> u32 {
    sum_bytes_u32(bytes, 1)
}

/// CRC-16/CCITT (`0x1021`, MSB-first, no final XOR) from `init`.
pub fn crc16_ccitt(bytes: &[u8], init: u16) -> u16 {
    Crc16Params {
        polynomial: 0x1021,
        seed: init,
        xor_out: 0,
        reflected: false,
        swap_bytes: false,
    }
    .compute(bytes)
}

/// CRC-32/ISO-HDLC ("zlib" CRC-32).
pub fn crc32_ieee(bytes: &[u8]) -> u32 {
    Crc32Params::ISO_HDLC.compute(bytes)
}

/// CRC-32/ISO-HDLC with `zero` (relative to `bytes`) read as zero bytes.
pub fn crc32_ieee_zeroed(bytes: &[u8], zero: Range<usize>) -> Result<u32> {
    Crc32Params::ISO_HDLC.compute_with_zeroed_range(bytes, zero)
}

/// One integrity check at a fixed place in a save image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    pub algorithm: Algorithm,
    /// Absolute offset of the stored value.
    pub field: usize,
    /// Absolute covered range.
    pub covers: Range<usize>,
}

impl Site {
    pub fn new(algorithm: Algorithm, field: usize, covers: Range<usize>) -> Self {
        Self {
            algorithm,
            field,
            covers,
        }
    }

    /// Absolute range of the stored value.
    pub fn field_range(&self) -> Range<usize> {
        self.field..self.field + self.algorithm.width()
    }

    /// The stored value (for [`Algorithm::Sum8Pair`], the sum byte).
    pub fn stored(&self, data: &[u8]) -> Result<u64> {
        let f = bytes_at(data, self.field, self.algorithm.width())?;
        Ok(match self.algorithm {
            Algorithm::Sum8Pair => u64::from(f[0]),
            Algorithm::Crc16Ccitt { .. } => u64::from(u16::from_le_bytes([f[0], f[1]])),
            Algorithm::OnePlusSum8 | Algorithm::Crc32Ieee { .. } => {
                u64::from(u32::from_le_bytes([f[0], f[1], f[2], f[3]]))
            }
        })
    }

    /// The value the covered bytes call for.
    pub fn compute(&self, data: &[u8]) -> Result<u64> {
        if self.covers.start > self.covers.end {
            return Err(Error::Malformed("checksum range is reversed".into()));
        }
        let covered = bytes_at(data, self.covers.start, self.covers.len())?;
        let rel = self.field.wrapping_sub(self.covers.start);
        Ok(match self.algorithm {
            Algorithm::Sum8Pair => {
                let rel = if self.covers.contains(&self.field) {
                    rel
                } else {
                    usize::MAX
                };
                u64::from(sum8_pair(covered, rel))
            }
            Algorithm::OnePlusSum8 => u64::from(one_plus_sum8(covered)),
            Algorithm::Crc16Ccitt { init } => u64::from(crc16_ccitt(covered, init)),
            Algorithm::Crc32Ieee { zero_field } => {
                let field = self.field_range();
                if zero_field && field.start >= self.covers.start && field.end <= self.covers.end {
                    u64::from(crc32_ieee_zeroed(covered, rel..rel + 4)?)
                } else {
                    u64::from(crc32_ieee(covered))
                }
            }
        })
    }

    /// Whether the stored value matches (for [`Algorithm::Sum8Pair`] the complement byte
    /// must also hold `!sum`).
    pub fn verify(&self, data: &[u8]) -> Result<bool> {
        let ok = self.stored(data)? == self.compute(data)?;
        Ok(match self.algorithm {
            Algorithm::Sum8Pair => {
                let f = bytes_at(data, self.field, 2)?;
                ok && f[1] == !f[0]
            }
            _ => ok,
        })
    }

    /// The stored bytes the covered range calls for.
    pub fn expected_bytes(&self, data: &[u8]) -> Result<Vec<u8>> {
        let v = self.compute(data)?;
        Ok(match self.algorithm {
            Algorithm::Sum8Pair => vec![v as u8, !(v as u8)],
            Algorithm::Crc16Ccitt { .. } => (v as u16).to_le_bytes().to_vec(),
            Algorithm::OnePlusSum8 | Algorithm::Crc32Ieee { .. } => {
                (v as u32).to_le_bytes().to_vec()
            }
        })
    }

    /// Store the computed value. Returns whether any byte changed.
    pub fn write(&self, data: &mut [u8]) -> Result<bool> {
        let want = self.expected_bytes(data)?;
        let f = formatkit_core::bytes_at_mut(data, self.field, want.len())?;
        let changed = f != want.as_slice();
        f.copy_from_slice(&want);
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::prelude::*;
    use super::*;

    #[test]
    fn crc_check_values() {
        assert_eq!(crc16_ccitt(b"123456789", 0xFFFF), 0x29B1);
        assert_eq!(crc16_ccitt(b"123456789", 0x0000), 0x31C3);
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn sum8_pair_is_invariant_under_its_own_store() {
        let mut b = vec![1u8, 2, 0, 0, 7, 9];
        let site = Site::new(Algorithm::Sum8Pair, 2, 0..6);
        site.write(&mut b).unwrap();
        assert_eq!(b[2], (1u8 + 2 + 7 + 9).wrapping_add(0xFF));
        assert_eq!(b[3], !b[2]);
        assert!(site.verify(&b).unwrap());
        // The plain sum of the stored block equals the sum byte.
        assert_eq!(sum_bytes_u8(&b, 0), b[2]);
        b[3] ^= 1;
        assert!(!site.verify(&b).unwrap());
    }

    #[test]
    fn zeroed_crc32_ignores_its_field() {
        let mut b = vec![0u8; 16];
        b[8] = 0x55;
        let site = Site::new(Algorithm::Crc32Ieee { zero_field: true }, 4, 0..16);
        site.write(&mut b).unwrap();
        let mut z = b.clone();
        z[4..8].fill(0);
        assert_eq!(site.stored(&b).unwrap(), u64::from(crc32_ieee(&z)));
        assert!(site.verify(&b).unwrap());
    }

    #[test]
    fn one_plus_sum8_seed() {
        assert_eq!(one_plus_sum8(&[]), 1);
        assert_eq!(one_plus_sum8(&[1, 1]), 3);
    }

    #[test]
    fn out_of_range_sites_error() {
        let site = Site::new(Algorithm::OnePlusSum8, 0, 4..40);
        assert!(site.compute(&[0u8; 8]).is_err());
        assert!(site.stored(&[0u8; 2]).is_err());
    }
}
