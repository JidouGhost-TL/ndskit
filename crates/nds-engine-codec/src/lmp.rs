//! `LMPK` and `LMP2` files: one engine's compression wrappers, each in front of one
//! payload.
//!
//! The engine's file loader compares the start of every file it reads against a
//! two-entry string table (`"LMP2"`, `"LMPK"`, tested `LMPK` first) and returns any other
//! file unchanged.
//!
//! - **`LMPK`**: u32 LE decoded size at +4, then one complete zlib stream (header,
//!   DEFLATE, Adler-32) from +8 to the end of the file; the loader inflates it with
//!   `Z_FINISH` and accepts only stream end.
//! - **`LMP2`**: from +4 an LZMA-alone header (properties byte, u32 dictionary size, u64
//!   decoded size; the loader checks the properties byte is at most `0xE0` and reads
//!   the low 32 bits of the size), then the range-coded stream to the end of the file,
//!   with no end marker.
//!
//! The loader allocates the decoded size plus a caller-chosen pad and NUL-terminates
//! when the pad is non-zero, so text payloads work as C strings.
#[allow(unused_imports)]
use crate::prelude::*;

use crate::{err, u32le, Result, MAX_OUTPUT};

pub const MAGIC_ZLIB: &[u8; 4] = b"LMPK";
pub const MAGIC_LZMA: &[u8; 4] = b"LMP2";

/// Which wrapper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `LMPK`, zlib.
    Zlib,
    /// `LMP2`, LZMA.
    Lzma,
}

impl Kind {
    pub fn sniff(data: &[u8]) -> Option<Self> {
        if data.len() < 8 {
            return None;
        }
        if data.starts_with(MAGIC_ZLIB) {
            Some(Self::Zlib)
        } else if data.starts_with(MAGIC_LZMA) && data.len() >= 17 {
            Some(Self::Lzma)
        } else {
            None
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Zlib => "lmpk",
            Self::Lzma => "lmp2",
        }
    }
}

/// A parsed wrapper. The stored stream is kept as is: the zlib streams come from
/// zlib's own deflate at levels 7–9 and the LZMA streams from the LZMA SDK reference
/// encoder (reproduced by `layer::reproduce` through `nds-lzma`), so [`LmpFile::to_bytes`]
/// rewrites the stored stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LmpFile {
    pub kind: Kind,
    /// Decoded size.
    pub size: u64,
    /// `LMP2` only: the LZMA properties byte and dictionary size.
    pub props: u8,
    pub dictionary: u32,
    /// The stream after the header.
    pub stream: Vec<u8>,
}

impl LmpFile {
    /// Strict parse; the stream must decode to exactly the declared size (zlib: and end
    /// exactly at the end of the file, with the Adler-32 checked).
    pub fn parse(data: &[u8]) -> Result<Self> {
        let kind = Kind::sniff(data).ok_or_else(|| crate::CodecError("LMP: bad magic".into()))?;
        let f = match kind {
            Kind::Zlib => Self {
                kind,
                size: u64::from(u32le(data, 4).unwrap()),
                props: 0,
                dictionary: 0,
                stream: data[8..].to_vec(),
            },
            Kind::Lzma => {
                let props = data[4];
                if props > 0xE0 {
                    return err(format!("LMP2: properties byte {props:#04x}"));
                }
                Self {
                    kind,
                    size: u64::from_le_bytes(data[9..17].try_into().unwrap()),
                    props,
                    dictionary: u32le(data, 5).unwrap(),
                    stream: data[17..].to_vec(),
                }
            }
        };
        f.decode()?;
        Ok(f)
    }

    pub fn decode(&self) -> Result<Vec<u8>> {
        if self.size > MAX_OUTPUT as u64 {
            return err("LMP: decoded size over limit");
        }
        let n = self.size as usize;
        let out = match self.kind {
            Kind::Zlib => formatkit_codec::zlib_inflate_with_limit(&self.stream, n)
                .ok_or_else(|| crate::CodecError("LMPK: zlib stream does not inflate".into()))?,
            #[cfg(feature = "std")]
            Kind::Lzma => {
                let mut alone = self.header()[4..].to_vec();
                alone.extend_from_slice(&self.stream);
                formatkit_codec::lzma_alone_decompress_with_limit(&alone, n)
                    .ok_or_else(|| crate::CodecError("LMP2: LZMA stream does not decode".into()))?
            }
            // formatkit's LZMA decoder (lzma-rs) needs `std`.
            #[cfg(not(feature = "std"))]
            Kind::Lzma => return err("LMP2: LZMA decoding needs the std feature"),
        };
        if out.len() != n {
            return err(format!(
                "{}: decoded {} bytes, header says {n}",
                self.kind.name(),
                out.len()
            ));
        }
        if self.kind == Kind::Zlib {
            // The stream must end exactly at the end of the file.
            let again = formatkit_codec::zlib_inflate_with_limit(
                &self.stream[..self.stream.len().saturating_sub(1)],
                n,
            );
            if again.as_deref() == Some(out.as_slice()) {
                return err("LMPK: bytes after the zlib stream");
            }
        }
        Ok(out)
    }

    fn header(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(17);
        match self.kind {
            Kind::Zlib => {
                v.extend_from_slice(MAGIC_ZLIB);
                v.extend_from_slice(&(self.size as u32).to_le_bytes());
            }
            Kind::Lzma => {
                v.extend_from_slice(MAGIC_LZMA);
                v.push(self.props);
                v.extend_from_slice(&self.dictionary.to_le_bytes());
                v.extend_from_slice(&self.size.to_le_bytes());
            }
        }
        v
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = self.header();
        v.extend_from_slice(&self.stream);
        v
    }

    /// An `LMPK` wrapper around `data` (formatkit's zlib encoder: decodes back to
    /// `data`, not byte-identical to the shipped streams).
    pub fn encode_zlib(data: &[u8]) -> Self {
        Self {
            kind: Kind::Zlib,
            size: data.len() as u64,
            props: 0,
            dictionary: 0,
            stream: formatkit_codec::zlib_compress(data),
        }
    }
}

/// Decode a whole wrapper.
pub fn decode(data: &[u8]) -> Result<Vec<u8>> {
    LmpFile::parse(data)?.decode()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use crate::prelude::*;

    #[test]
    fn zlib_round_trip_and_trailing() {
        let d = b"<?xml version=\"1.0\"?><a><b/><b/><b/></a>".repeat(20);
        let f = LmpFile::encode_zlib(&d);
        let b = f.to_bytes();
        assert_eq!(decode(&b).unwrap(), d);
        let mut t = b.clone();
        t.push(0);
        assert!(LmpFile::parse(&t).is_err());
    }
}
