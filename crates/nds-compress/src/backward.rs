//! The backward-running LZ scheme used for compressed ARM9 overlays and the compressed
//! ARM9 static module.
//!
//! Provenance: the layout below is our own reading of the in-ROM routine that crt0 calls
//! on the static module and the overlay loader calls on a compressed overlay (decompiled
//! with Ghidra from retail images, e.g. A3PJ `0x02000950`); NitroSDK 3.0
//! `include/nitro/mi/uncompress.h` names that routine `MIi_UncompressBackward(void
//! *bottom)` and documents its argument as the address one past the packed data, with the
//! descriptor stored immediately below it. No SDK source was used.
//!
//! The routine reads only the last 8 bytes below `bottom`, as two little-endian words:
//!
//! | offset      | content                                                            |
//! |-------------|--------------------------------------------------------------------|
//! | `bottom-8`  | bits 0..24: length of the packed region (ends at `bottom`, includes the footer) |
//! |             | bits 24..32: length of the footer + padding at the top of that region |
//! | `bottom-4`  | bytes the image grows by: decoded end = `bottom` + this value       |
//!
//! Everything below the packed region is stored raw and is left untouched. Decoding runs
//! from high addresses to low: the input cursor starts below the footer and the output
//! cursor at the decoded end; each step pre-decrements. A flag byte supplies eight tokens,
//! most significant bit first. A clear bit copies one byte. A set bit reads two bytes,
//! `hi` then `lo`; `((hi & 0x0F) << 8 | lo) + 2` is a displacement above the current output
//! position (so the copy distance is 3..=4098) and `(hi >> 4) + 3` bytes (3..=18) are copied
//! one at a time, overlap allowed. The loop stops as soon as the input cursor reaches the
//! bottom of the packed region (checked before each flag byte and after every token). The
//! output overwrites the packed bytes in place; in a well-formed image the two cursors meet
//! exactly at the bottom of the packed region.
#[allow(unused_imports)]
use crate::prelude::*;

use core::fmt;

/// Bytes of the footer the decoder reads.
pub const FOOTER_LEN: usize = 8;

/// The descriptor stored just below a packed image's end (`bottom`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Footer {
    /// Bytes at the top of the packed region that hold this footer and its padding.
    pub footer_len: u8,
    /// Length of the packed region, which ends at `bottom` (24 bits).
    pub packed_len: u32,
    /// Growth: the decoded image is this many bytes longer than the stored one.
    pub extra_len: u32,
}

impl Footer {
    /// Read the footer from the last 8 bytes of `image` (which must end at `bottom`).
    /// Only the field relations that do not depend on `image`'s length are checked here.
    pub fn parse(image: &[u8]) -> Result<Self, BackwardError> {
        let n = image.len();
        if n < FOOTER_LEN {
            return Err(BackwardError::TooShort(n));
        }
        let w = |at: usize| {
            u32::from_le_bytes([image[at], image[at + 1], image[at + 2], image[at + 3]])
        };
        let (packed, extra) = (w(n - 8), w(n - 4));
        Ok(Self {
            footer_len: (packed >> 24) as u8,
            packed_len: packed & 0x00FF_FFFF,
            extra_len: extra,
        })
    }

    /// The two footer words, little-endian.
    pub fn to_bytes(&self) -> [u8; FOOTER_LEN] {
        let mut out = [0u8; FOOTER_LEN];
        out[..4]
            .copy_from_slice(&(self.packed_len | (u32::from(self.footer_len) << 24)).to_le_bytes());
        out[4..].copy_from_slice(&self.extra_len.to_le_bytes());
        out
    }

    /// Check the footer against an image of `stored_len` bytes and return the decoded length.
    pub fn validate(&self, stored_len: usize, max_output: usize) -> Result<usize, BackwardError> {
        let (fl, pl) = (usize::from(self.footer_len), self.packed_len as usize);
        if fl < FOOTER_LEN || fl > pl || pl > stored_len {
            return Err(BackwardError::BadFooter {
                footer_len: self.footer_len,
                packed_len: self.packed_len,
                stored_len,
            });
        }
        let total = stored_len
            .checked_add(self.extra_len as usize)
            .filter(|&t| t <= max_output)
            .ok_or(BackwardError::TooLarge {
                stored_len,
                extra_len: self.extra_len,
                max_output,
            })?;
        Ok(total)
    }
}

/// Why a backward-packed image could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackwardError {
    /// Fewer bytes than a footer.
    TooShort(usize),
    /// Footer fields are inconsistent with each other or with the image length.
    BadFooter {
        footer_len: u8,
        packed_len: u32,
        stored_len: usize,
    },
    /// The decoded image would exceed the caller's limit.
    TooLarge {
        stored_len: usize,
        extra_len: u32,
        max_output: usize,
    },
    /// A token needs input bytes below the packed region (offset of the token).
    Truncated { at: usize },
    /// A back-reference points past the decoded end (output offset of the copy).
    BadReference { at: usize, displacement: usize },
    /// Output would overwrite packed bytes not yet read (output and input offsets).
    Overrun { out: usize, input: usize },
    /// Input ran out with the output cursor above the packed region's bottom: the
    /// decoded image would contain leftover packed bytes.
    Unbalanced { out: usize, bottom: usize },
    /// The decoded length does not match what the container declares.
    SizeMismatch { decoded: usize, expected: usize },
    /// The ARM9 module parameters could not be located or are inconsistent.
    ModuleParams(String),
}

impl fmt::Display for BackwardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort(n) => write!(f, "backward image of {n} bytes is shorter than its 8-byte footer"),
            Self::BadFooter { footer_len, packed_len, stored_len } => write!(
                f,
                "bad backward footer: footer length {footer_len}, packed length {packed_len}, image {stored_len} bytes"
            ),
            Self::TooLarge { stored_len, extra_len, max_output } => write!(
                f,
                "backward image of {stored_len} bytes grows by {extra_len}, over the {max_output}-byte limit"
            ),
            Self::Truncated { at } => write!(f, "backward token at offset 0x{at:x} reads below the packed region"),
            Self::BadReference { at, displacement } => write!(
                f,
                "backward reference at output offset 0x{at:x} (displacement {displacement}) points past the decoded end"
            ),
            Self::Overrun { out, input } => write!(
                f,
                "backward output at 0x{out:x} overwrites unread input at 0x{input:x}"
            ),
            Self::Unbalanced { out, bottom } => write!(
                f,
                "backward input exhausted with output at 0x{out:x}, above the packed bottom 0x{bottom:x}"
            ),
            Self::SizeMismatch { decoded, expected } => {
                write!(f, "backward image decoded to {decoded} bytes, expected {expected}")
            }
            Self::ModuleParams(m) => write!(f, "ARM9 module parameters: {m}"),
        }
    }
}

impl core::error::Error for BackwardError {}

/// Decode a packed image that ends at its footer (`image.len()` is `bottom`). Returns the
/// whole decoded image: the raw prefix followed by the expanded region.
pub fn decode(image: &[u8], max_output: usize) -> Result<Vec<u8>, BackwardError> {
    let footer = Footer::parse(image)?;
    let total = footer.validate(image.len(), max_output)?;
    let bottom = image.len() - footer.packed_len as usize;
    let mut buf = Vec::with_capacity(total);
    buf.extend_from_slice(image);
    buf.resize(total, 0);
    let mut inp = image.len() - usize::from(footer.footer_len);
    let mut out = total;
    'outer: while inp > bottom {
        inp -= 1;
        let mut flags = buf[inp];
        for _ in 0..8 {
            let token = inp;
            if flags & 0x80 == 0 {
                if inp <= bottom {
                    return Err(BackwardError::Truncated { at: token });
                }
                inp -= 1;
                if out <= inp {
                    return Err(BackwardError::Overrun {
                        out: out - 1,
                        input: inp,
                    });
                }
                out -= 1;
                buf[out] = buf[inp];
            } else {
                if inp < bottom + 2 {
                    return Err(BackwardError::Truncated { at: token });
                }
                let (hi, lo) = (buf[inp - 1], buf[inp - 2]);
                inp -= 2;
                let displacement = ((usize::from(hi & 0x0F) << 8) | usize::from(lo)) + 2;
                let len = usize::from(hi >> 4) + 3;
                if out < inp + len {
                    return Err(BackwardError::Overrun {
                        out: out.saturating_sub(len),
                        input: inp,
                    });
                }
                if out + displacement >= total {
                    return Err(BackwardError::BadReference {
                        at: out,
                        displacement,
                    });
                }
                for _ in 0..len {
                    let b = buf[out + displacement];
                    out -= 1;
                    buf[out] = b;
                }
            }
            flags <<= 1;
            if inp <= bottom {
                break 'outer;
            }
        }
    }
    if out != inp {
        return Err(BackwardError::Unbalanced { out, bottom });
    }
    Ok(buf)
}

/// Non-panicking check: `Some(decoded)` only if `image` ends in a valid footer and decodes
/// cleanly under the strict rules of [`decode`].
pub fn probe(image: &[u8], max_output: usize) -> Option<Vec<u8>> {
    decode(image, max_output).ok()
}

/// Decode a compressed overlay as the loader does: the packed image is the first
/// `entry.compressed_size` bytes of the stored file, and it must expand to `ram_size`.
pub fn decode_overlay(
    compressed_size: u32,
    ram_size: u32,
    stored: &[u8],
    max_output: usize,
) -> Result<Vec<u8>, BackwardError> {
    let n = compressed_size as usize;
    let packed = stored.get(..n).ok_or(BackwardError::BadFooter {
        footer_len: 0,
        packed_len: compressed_size,
        stored_len: stored.len(),
    })?;
    let out = decode(packed, max_output)?;
    if out.len() != ram_size as usize {
        return Err(BackwardError::SizeMismatch {
            decoded: out.len(),
            expected: ram_size as usize,
        });
    }
    Ok(out)
}

/// Magic words the SDK build places in the ARM9 module parameter block (at +0x1C and
/// +0x20) and at the start of the ROM trailer that follows the ARM9 binary.
pub const MODULE_PARAMS_MAGIC: [u32; 2] = [0xDEC0_0621, 0x2106_C0DE];

/// The fields of the ARM9 module-parameter block that the crt0 startup uses, as observed
/// in our own disassembly of crt0: `+0x00..+0x08` delimit the autoload table (the last
/// thing in the static module; 12-byte records on NITRO titles, larger on TWL builds) and
/// its data, `+0x0C..+0x10` the BSS it
/// zeroes, and `+0x14` is passed to the backward decoder (a RAM address, 0 when the module
/// is stored raw).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleParams {
    /// Offset of the block inside the ARM9 binary.
    pub offset: usize,
    /// `+0x04`: end of the autoload table, i.e. of the expanded static module (RAM address).
    pub static_end: u32,
    /// `+0x14`: end of the packed static module (RAM address), 0 if not compressed.
    pub compressed_end: u32,
}

fn word(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4)
        .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
}

/// Locate the ARM9 module parameters of a binary loaded at `ram_address`: via the ROM
/// trailer that follows the ARM9 binary (`trailer` = the bytes right after it; word 0 is
/// `0xDEC00621` (the bytes `21 06 C0 DE`, as at block + 0x1C), word 1 the block's offset) when present, else by scanning the binary for
/// the magic pair at block + 0x1C. A candidate must also look like a real block (ordered
/// RAM addresses at or above `ram_address`, a packed end inside the binary), which rejects
/// non-SDK binaries that merely contain the magic.
pub fn find_module_params(arm9: &[u8], trailer: &[u8], ram_address: u32) -> Option<ModuleParams> {
    let at_offset = |off: usize| -> Option<ModuleParams> {
        if word(arm9, off + 0x1C)? != MODULE_PARAMS_MAGIC[0]
            || word(arm9, off + 0x20)? != MODULE_PARAMS_MAGIC[1]
        {
            return None;
        }
        let f: Vec<u32> = (0..6)
            .map(|i| word(arm9, off + 4 * i))
            .collect::<Option<_>>()?;
        let image_end = u64::from(ram_address) + arm9.len() as u64;
        let plausible = f[0] >= ram_address
            && f[0] <= f[1]
            && f[2] >= ram_address
            && f[3] <= f[4]
            && (f[5] == 0 || (f[5] > ram_address && u64::from(f[5]) <= image_end));
        plausible.then_some(ModuleParams {
            offset: off,
            static_end: f[1],
            compressed_end: f[5],
        })
    };
    if word(trailer, 0) == Some(MODULE_PARAMS_MAGIC[0]) {
        if let Some(p) = word(trailer, 4).and_then(|o| at_offset(o as usize)) {
            return Some(p);
        }
    }
    (0..arm9.len().saturating_sub(0x24))
        .step_by(4)
        .find_map(at_offset)
}

/// Length of the NITRO module footer that follows the ARM9 static image in the ROM (official ROM layout:
/// `0xDEC00621`, the module-params offset, a zero word).
pub const NITRO_FOOTER_LEN: usize = 12;

fn packed_nitro_footer(tail: &[u8]) -> bool {
    tail.len() == NITRO_FOOTER_LEN
        && u32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]) == MODULE_PARAMS_MAGIC[0]
        && tail[8..12] == [0, 0, 0, 0]
}

/// Expand the ARM9 static module as crt0 does. `arm9` is the binary as stored (loaded at
/// `ram_address`), `params` its module parameters. Returns `Ok(None)` when the module is
/// not compressed; otherwise the expanded module, whose length must reach the declared
/// static end.
pub fn decode_arm9(
    arm9: &[u8],
    ram_address: u32,
    params: &ModuleParams,
    max_output: usize,
) -> Result<Option<Vec<u8>>, BackwardError> {
    if params.compressed_end == 0 {
        return Ok(None);
    }
    let end = params
        .compressed_end
        .checked_sub(ram_address)
        .map(|e| e as usize)
        .filter(|&e| e <= arm9.len())
        .ok_or_else(|| {
            BackwardError::ModuleParams(format!(
                "compressed end 0x{:08x} lies outside the {}-byte image at 0x{ram_address:08x}",
                params.compressed_end,
                arm9.len()
            ))
        })?;
    let out = decode(&arm9[..end], max_output)?;
    let expected = params.static_end.wrapping_sub(ram_address) as usize;
    // Some builds packed the 12-byte NITRO module footer (magic 0xDEC00621, module-params offset, 0) together
    // with the module, so the stream expands to exactly static end + that footer. The bytes are kept as
    // decoded (a re-encode must reproduce the stored stream); only the length check accepts them.
    if params.static_end != 0
        && out.len() == expected + NITRO_FOOTER_LEN
        && packed_nitro_footer(&out[expected..])
    {
        return Ok(Some(out));
    }
    if params.static_end != 0 && out.len() != expected {
        return Err(BackwardError::SizeMismatch {
            decoded: out.len(),
            expected,
        });
    }
    Ok(Some(out))
}

/// Match-selection rules of a backward encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodeRules {
    /// Allow a copy longer than its distance (reading bytes the same copy writes).
    pub overlap: bool,
    /// Candidates examined per position (`None`: every one in the window).
    pub chain: Option<usize>,
    /// Which token boundary the packed part ends at (where the raw prefix begins).
    pub cut: Cut,
}

/// How an encoder chooses the boundary between the raw prefix and the packed part.
///
/// The packed part expands in place when its saving (output produced minus stream
/// bytes consumed) at the cut is at least the saving at every earlier token boundary;
/// all three choices satisfy that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cut {
    /// The boundary with the most saving; among equals, the whole image when it is
    /// one of them, else the last one (the most tokens).
    MostSavingLast,
    /// The boundary with the most saving; among equals, the whole image when it is
    /// one of them, else the first one (the longest raw prefix).
    MostSavingFirst,
    /// The first boundary whose saving exceeds the saving of packing the whole image,
    /// else the whole image. That boundary is in-place safe by construction (every
    /// earlier one saves no more than the whole image), but it need not be the one
    /// with the most saving.
    FirstBeyondWhole,
}

impl EncodeRules {
    /// [`encode`]'s rules: overlapping copies, a 128-candidate search.
    pub const DEFAULT: Self = Self {
        overlap: true,
        chain: Some(128),
        cut: Cut::MostSavingLast,
    };
    /// The rules of the shipped compressed overlays and static modules we compared
    /// (corpus-derived, see [`encode_with`]): greedy longest match over the whole
    /// window, nearest distance on ties, no copy longer than its distance, and the
    /// first cut that saves more than packing the whole image.
    pub const SHIPPED: Self = Self {
        overlap: false,
        chain: None,
        cut: Cut::FirstBeyondWhole,
    };
    /// [`Self::SHIPPED`]'s token choice with the most-saving cut (first among equals),
    /// the reading an earlier, smaller sample supported; kept as a fallback rule set.
    pub const SHIPPED_MOST_SAVING: Self = Self {
        overlap: false,
        chain: None,
        cut: Cut::MostSavingFirst,
    };
}

/// Pack `data` so that [`decode`] restores it, choosing the longest packed suffix that
/// can be expanded in place. Returns `None` when packing would not shrink the data. The
/// output is valid but not byte-identical to Nintendo's tool.
pub fn encode(data: &[u8]) -> Option<Vec<u8>> {
    encode_with(data, EncodeRules::DEFAULT)
}

/// [`encode`] under explicit match-selection rules. With [`EncodeRules::SHIPPED`] the
/// token choice follows our reading of shipped streams (no official description): at
/// each position the longest match whose length does not exceed its distance, the
/// nearest such distance on ties, a literal below 3 bytes; the packed part ends at the
/// first token boundary whose saving exceeds that of packing the whole image (the whole
/// image when there is none). See [`Cut`] for the other cut choices.
pub fn encode_with(data: &[u8], rules: EncodeRules) -> Option<Vec<u8>> {
    const MIN: usize = 3;
    const MAX_LEN: usize = 18;
    const MAX_DIST: usize = 4098;
    let chain_limit = rules.chain.unwrap_or(usize::MAX);
    let n = data.len();
    // Work on the reversed data so that the decoder's output order is forward.
    let r: Vec<u8> = data.iter().rev().copied().collect();
    let mut stream: Vec<u8> = Vec::new();
    // (input consumed, output produced) after each token.
    let mut marks: Vec<(usize, usize)> = vec![(0, 0)];
    let mut head = vec![usize::MAX; 1 << 16];
    let mut prev = vec![usize::MAX; n];
    let hash = |i: usize| {
        ((usize::from(r[i]) << 8) ^ (usize::from(r[i + 1]) << 4) ^ usize::from(r[i + 2])) & 0xFFFF
    };
    let insert = |i: usize, head: &mut [usize], prev: &mut [usize]| {
        if i + MIN <= n {
            let h = hash(i);
            prev[i] = head[h];
            head[h] = i;
        }
    };
    let mut flag_at = 0usize;
    let mut bit = 8;
    let mut k = 0usize;
    while k < n {
        if bit == 8 {
            flag_at = stream.len();
            stream.push(0);
            bit = 0;
        }
        let (mut best_len, mut best_dist) = (0usize, 0usize);
        if k + MIN <= n {
            let mut cand = head[hash(k)];
            let mut steps = 0;
            while cand != usize::MAX && steps < chain_limit {
                let dist = k - cand;
                if dist > MAX_DIST {
                    break;
                }
                if dist >= MIN {
                    let full = MAX_LEN.min(n - k);
                    let max = if rules.overlap { full } else { full.min(dist) };
                    let mut l = 0;
                    while l < max && r[cand + l] == r[k + l] {
                        l += 1;
                    }
                    if l > best_len {
                        (best_len, best_dist) = (l, dist);
                        if l == full {
                            break;
                        }
                    }
                }
                cand = prev[cand];
                steps += 1;
            }
        }
        if best_len >= MIN {
            stream[flag_at] |= 0x80 >> bit;
            let field = ((best_len - MIN) << 12) | (best_dist - 3);
            stream.push((field >> 8) as u8);
            stream.push(field as u8);
            for i in k..k + best_len {
                insert(i, &mut head, &mut prev);
            }
            k += best_len;
        } else {
            stream.push(r[k]);
            insert(k, &mut head, &mut prev);
            k += 1;
        }
        bit += 1;
        marks.push((stream.len(), k));
    }
    // The cut: a prefix of tokens that expands in place, i.e. at every earlier token
    // boundary i, output produced since i covers input consumed since i.
    let gain = |&(s, k): &(usize, usize)| k as isize - s as isize;
    let last = marks.len() - 1;
    let best = match rules.cut {
        Cut::FirstBeyondWhole => {
            let whole = gain(&marks[last]);
            (1..last).find(|&j| gain(&marks[j]) > whole).unwrap_or(last)
        }
        Cut::MostSavingFirst | Cut::MostSavingLast => {
            let mut best = 0usize;
            let mut max_gain = 0isize;
            for (j, m) in marks.iter().enumerate() {
                let g = gain(m);
                if g > max_gain || (g == max_gain && rules.cut == Cut::MostSavingLast) {
                    best = j;
                    max_gain = g;
                }
            }
            if gain(&marks[last]) == max_gain {
                last
            } else {
                best
            }
        }
    };
    let (s, k) = marks[best];
    let raw = n - k;
    let pad = (4 - (raw + s) % 4) % 4;
    let footer_len = FOOTER_LEN + pad;
    let stored = raw + s + footer_len;
    if s == 0 || stored >= n {
        return None;
    }
    let mut out = Vec::with_capacity(stored);
    out.extend_from_slice(&data[..raw]);
    out.extend(stream[..s].iter().rev());
    out.resize(raw + s + pad, 0xFF);
    let footer = Footer {
        footer_len: footer_len as u8,
        packed_len: (s + footer_len) as u32,
        extra_len: (n - stored) as u32,
    };
    out.extend_from_slice(&footer.to_bytes());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::prelude::*;

    const MAX: usize = 1 << 24;

    /// Build a packed image by hand from a forward token stream (as the decoder reads
    /// it), a raw prefix and the decoded length.
    fn image(prefix: &[u8], stream: &[u8], decoded_len: usize) -> Vec<u8> {
        let mut v = prefix.to_vec();
        v.extend(stream.iter().rev());
        while !v.len().is_multiple_of(4) {
            v.push(0xFF);
        }
        let footer_len = v.len() - prefix.len() - stream.len() + FOOTER_LEN;
        let stored = v.len() + FOOTER_LEN;
        let f = Footer {
            footer_len: footer_len as u8,
            packed_len: (stream.len() + footer_len) as u32,
            extra_len: (decoded_len - stored) as u32,
        };
        v.extend_from_slice(&f.to_bytes());
        v
    }

    #[test]
    fn hand_built_literals_and_reference() {
        // "prefix" stays raw; "ABC" x 12 is produced from the end: literals C, B, A, then
        // an 18-byte and a 15-byte copy at displacement 2 (distance 3).
        let mut want = b"prefix".to_vec();
        want.extend_from_slice(&b"ABC".repeat(12));
        // Tokens: literals C, B, A, then references of 18 bytes, 15 bytes.
        let stream = [0b0001_1000, b'C', b'B', b'A', 0xF0, 0x00, 0xC0, 0x00];
        let img = image(b"prefix", &stream, want.len());
        assert_eq!(decode(&img, MAX).unwrap(), want);
    }

    #[test]
    fn footer_round_trip_and_validation() {
        let f = Footer {
            footer_len: 11,
            packed_len: 0x03BC54,
            extra_len: 0x26590,
        };
        let mut img = vec![0u8; 4];
        img.extend_from_slice(&f.to_bytes());
        assert_eq!(Footer::parse(&img).unwrap(), f);
        assert!(matches!(
            f.validate(12, MAX),
            Err(BackwardError::BadFooter { .. })
        ));
        let short = Footer {
            footer_len: 4,
            packed_len: 12,
            extra_len: 0,
        };
        assert!(matches!(
            short.validate(12, MAX),
            Err(BackwardError::BadFooter { .. })
        ));
        let big = Footer {
            footer_len: 8,
            packed_len: 12,
            extra_len: u32::MAX,
        };
        assert!(matches!(
            big.validate(12, MAX),
            Err(BackwardError::TooLarge { .. })
        ));
        assert!(matches!(
            Footer::parse(&[0; 7]),
            Err(BackwardError::TooShort(7))
        ));
    }

    #[test]
    fn bad_reference_and_overrun_are_rejected() {
        // A reference with displacement beyond what has been written.
        let stream = [0b1000_0000, 0x0F, 0xFF];
        let img = image(b"0123456789abcdef", &stream, 16 + 3 + 1 + 8 + 3);
        assert!(matches!(
            decode(&img, MAX),
            Err(BackwardError::BadReference { .. })
        ));
        // Literal-only stream with no growth: output would overwrite unread input.
        let stream = [0, 1, 2, 3, 4, 5, 6, 7, 8];
        let img = image(&[], &stream, 20);
        assert!(decode(&img, MAX).is_err());
    }

    #[test]
    fn unbalanced_growth_is_rejected() {
        let mut want = b"prefix".to_vec();
        want.extend_from_slice(&b"ABC".repeat(12));
        let stream = [0b0001_1000, b'C', b'B', b'A', 0xF0, 0x00, 0xC0, 0x00];
        let mut img = image(b"prefix", &stream, want.len());
        // Claim one byte less growth than the stream produces.
        let n = img.len();
        let extra = u32::from_le_bytes(img[n - 4..].try_into().unwrap()) - 1;
        img[n - 4..].copy_from_slice(&extra.to_le_bytes());
        assert!(decode(&img, MAX).is_err());
    }

    fn samples() -> Vec<Vec<u8>> {
        let mut s = vec![
            b"abcabcabcabcabcabc-ndskit-ndskit-ndskit".repeat(40),
            vec![0u8; 5000],
            (0..20000u32).map(|i| (i * 7 % 251) as u8).collect(),
        ];
        let mut x = 0x1234_5678u32;
        let mut mixed = Vec::new();
        for i in 0..30000 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            mixed.push(if i % 16 == 0 {
                (x >> 24) as u8
            } else {
                (i / 64) as u8
            });
        }
        s.push(mixed);
        s
    }

    #[test]
    fn encoder_round_trips() {
        for data in samples() {
            let enc = encode(&data).unwrap_or_else(|| panic!("compressible {}", data.len()));
            assert!(enc.len() < data.len());
            assert_eq!(decode(&enc, MAX).unwrap(), data);
            assert_eq!(probe(&enc, MAX).as_deref(), Some(&data[..]));
        }
    }

    #[test]
    fn incompressible_input_is_not_packed() {
        let mut x = 1u32;
        let noise: Vec<u8> = (0..4096)
            .map(|_| {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (x >> 16) as u8
            })
            .collect();
        if let Some(enc) = encode(&noise) {
            assert_eq!(decode(&enc, MAX).unwrap(), noise);
        }
        assert!(encode(b"ab").is_none());
    }

    #[test]
    fn never_panics_on_corruption() {
        let enc = encode(&samples()[3]).unwrap();
        for n in 0..enc.len().min(400) {
            let _ = decode(&enc[..n], MAX);
        }
        let mut x = 7u32;
        for _ in 0..2000 {
            let mut c = enc.clone();
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let at = (x as usize >> 4) % c.len();
            c[at] ^= (x >> 24) as u8 | 1;
            let _ = probe(&c, MAX);
        }
    }

    #[test]
    fn module_params_found_by_trailer_and_scan() {
        let mut arm9 = vec![0u8; 0x200];
        let off = 0x100;
        let put = |b: &mut [u8], at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut arm9, off, 0x0200_03DC);
        put(&mut arm9, off + 4, 0x0200_0400);
        put(&mut arm9, off + 8, 0x0200_0300);
        put(&mut arm9, off + 0x0C, 0x0200_0400);
        put(&mut arm9, off + 0x10, 0x0200_0500);
        put(&mut arm9, off + 0x14, 0);
        put(&mut arm9, off + 0x1C, MODULE_PARAMS_MAGIC[0]);
        put(&mut arm9, off + 0x20, MODULE_PARAMS_MAGIC[1]);
        let mut trailer = vec![0u8; 12];
        put(&mut trailer, 0, MODULE_PARAMS_MAGIC[0]);
        put(&mut trailer, 4, off as u32);
        let p = find_module_params(&arm9, &trailer, 0x0200_0000).unwrap();
        assert_eq!(p.offset, off);
        assert_eq!(
            find_module_params(&arm9, &[], 0x0200_0000).unwrap().offset,
            off
        );
        assert_eq!(decode_arm9(&arm9, 0x0200_0000, &p, MAX).unwrap(), None);
        // The magic alone (as in a non-SDK binary) is not enough.
        put(&mut arm9, off, 0xE730);
        assert_eq!(find_module_params(&arm9, &[], 0x0200_0000), None);
    }

    #[test]
    fn arm9_round_trip() {
        // A synthetic static module: crt0-like raw head, then compressible body.
        let mut module = vec![0xEAu8; 0x800];
        module.extend(samples()[0].iter());
        let ram = 0x0200_0000u32;
        let enc = encode(&module).unwrap();
        let mut arm9 = enc.clone();
        let params = ModuleParams {
            offset: 0,
            static_end: ram + module.len() as u32,
            compressed_end: ram + enc.len() as u32,
        };
        arm9.extend_from_slice(&[0; 12]);
        assert_eq!(
            decode_arm9(&arm9, ram, &params, MAX).unwrap().unwrap(),
            module
        );
    }

    #[test]
    fn arm9_with_packed_nitro_footer_is_accepted_as_decoded() {
        // The module and its 12-byte NITRO footer packed as one stream: the expansion is static end + 12,
        // kept byte for byte; any other overrun is still a size mismatch.
        let mut module = vec![0xEAu8; 0x800];
        module.extend(samples()[0].iter());
        let ram = 0x0200_0000u32;
        let static_end = ram + module.len() as u32;
        let mut packed = module.clone();
        packed.extend_from_slice(&MODULE_PARAMS_MAGIC[0].to_le_bytes());
        packed.extend_from_slice(&0x0B64u32.to_le_bytes());
        packed.extend_from_slice(&[0; 4]);
        let enc = encode(&packed).unwrap();
        let params = ModuleParams {
            offset: 0,
            static_end,
            compressed_end: ram + enc.len() as u32,
        };
        assert_eq!(
            decode_arm9(&enc, ram, &params, MAX).unwrap().unwrap(),
            packed
        );
        let mut junk = module.clone();
        junk.extend_from_slice(&[0x55; 12]);
        let enc = encode(&junk).unwrap();
        let params = ModuleParams {
            compressed_end: ram + enc.len() as u32,
            ..params
        };
        assert!(matches!(
            decode_arm9(&enc, ram, &params, MAX),
            Err(BackwardError::SizeMismatch { .. })
        ));
    }

    #[test]
    fn every_cut_rule_expands_in_place() {
        // An incompressible head ahead of a compressible tail gives a raw prefix; the
        // cut rules may pick different boundaries, and each must still decode.
        let mut data: Vec<u8> = (0..3000u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        data.extend(samples()[0].iter());
        let mut sizes = Vec::new();
        for cut in [
            Cut::MostSavingLast,
            Cut::MostSavingFirst,
            Cut::FirstBeyondWhole,
        ] {
            let rules = EncodeRules {
                cut,
                ..EncodeRules::SHIPPED
            };
            let enc = encode_with(&data, rules).unwrap();
            assert_eq!(decode(&enc, MAX).unwrap(), data, "{cut:?}");
            sizes.push(enc.len());
        }
        // The most-saving cuts are never larger than the first-beyond-whole cut.
        assert!(sizes[0] <= sizes[2] && sizes[1] <= sizes[2]);
    }
}
