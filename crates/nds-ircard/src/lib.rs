//! Infrared game cards: the transport a DS program uses to reach the infrared transceiver that sits on the
//! game card's SPI bus (the bus the card backup memory uses).
//!
//! No official document describes this device. Everything here is derived from our own decompiles of
//! shipped programs that drive the card SPI from the ARM9 themselves; the research notes keep the
//! addresses and the emulator traces of the bytes those programs clock out:
//!
//! * The program takes the card bus (`CARD_LockBackup`) and writes `AUXSPICNT` (0x040001A0) with
//!   [`SPICNT_HOLD`] (enable, chip-select held) for every byte but the last, and [`SPICNT_LAST`] (the same
//!   without the chip-select-hold bit, 0x40) for the last byte of a command.
//! * Each byte goes through `AUXSPIDATA` (0x040001A2), busy-waiting on `AUXSPICNT` bit 7.
//! * The first byte is a command: [`CMD_RECEIVE`] (then one length byte, at most [`MAX_RECEIVE`], then that
//!   many data bytes), [`CMD_SEND`] (then one encoded [`Frame`]), or [`CMD_STATUS`] (one further byte).
//! * Data bytes in both directions are XOR-ed with [`XOR_KEY`].
//! * A sent frame is `kind, session, checksum (u16 LE), payload...`; the checksum is [`checksum`] over the
//!   whole frame with the checksum field zero.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

#[cfg(not(feature = "std"))]
extern crate alloc;
#[cfg(not(feature = "std"))]
use alloc::vec::Vec;

/// `AUXSPICNT` for every byte of a command except the last (chip select held).
pub const SPICNT_HOLD: u16 = 0xA042;
/// `AUXSPICNT` for the last byte of a command (chip select released).
pub const SPICNT_LAST: u16 = 0xA002;
/// Command: read one received block (length byte, then data).
pub const CMD_RECEIVE: u8 = 0x01;
/// Command: transmit one frame.
pub const CMD_SEND: u8 = 0x02;
/// Command followed by exactly one more byte (sent by the programs' wake-up path).
pub const CMD_STATUS: u8 = 0x04;
/// Obfuscation applied to every data byte.
pub const XOR_KEY: u8 = 0xAA;
/// Largest length byte a receive accepts; anything larger is treated as 0.
pub const MAX_RECEIVE: u8 = 0x85;
/// Frame header size (kind, session, checksum).
pub const HEADER: usize = 4;

/// The frame checksum: bytes are summed as big-endian 16-bit words (even index = high byte), and the
/// carries are folded back twice.
pub fn checksum(bytes: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    for (i, &b) in bytes.iter().enumerate() {
        sum += if i & 1 == 0 {
            (b as u32) << 8
        } else {
            b as u32
        };
    }
    let s = (sum & 0xFFFF) + (sum >> 16);
    ((s + (s >> 16)) & 0xFFFF) as u16
}

/// XOR every byte with [`XOR_KEY`] (its own inverse).
pub fn obfuscate(bytes: &mut [u8]) {
    for b in bytes {
        *b ^= XOR_KEY;
    }
}

/// One transmitted frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub session: u8,
    pub payload: Vec<u8>,
}

/// Decode errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Truncated,
    BadCommand(u8),
    Checksum { stored: u16, computed: u16 },
    Length(u8),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Error::Truncated => write!(f, "truncated"),
            Error::BadCommand(c) => write!(f, "unexpected command byte {c:#04x}"),
            Error::Checksum { stored, computed } => {
                write!(f, "checksum {stored:#06x} != {computed:#06x}")
            }
            Error::Length(n) => write!(f, "receive length {n:#04x} > {MAX_RECEIVE:#04x}"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for Error {}

impl Frame {
    /// The plain frame bytes with the checksum filled in.
    pub fn plain(&self) -> Vec<u8> {
        let mut f = Vec::with_capacity(HEADER + self.payload.len());
        f.extend_from_slice(&[self.kind, self.session, 0, 0]);
        f.extend_from_slice(&self.payload);
        let c = checksum(&f);
        f[2..4].copy_from_slice(&c.to_le_bytes());
        f
    }

    /// The bytes a program clocks out for this frame: [`CMD_SEND`], then the obfuscated frame.
    pub fn encode_send(&self) -> Vec<u8> {
        let mut f = self.plain();
        obfuscate(&mut f);
        let mut out = Vec::with_capacity(f.len() + 1);
        out.push(CMD_SEND);
        out.extend_from_slice(&f);
        out
    }

    /// Parse plain frame bytes and verify the checksum.
    pub fn from_plain(f: &[u8]) -> Result<Self, Error> {
        if f.len() < HEADER {
            return Err(Error::Truncated);
        }
        let stored = u16::from_le_bytes([f[2], f[3]]);
        let mut z = f.to_vec();
        z[2] = 0;
        z[3] = 0;
        let computed = checksum(&z);
        if stored != computed {
            return Err(Error::Checksum { stored, computed });
        }
        Ok(Self {
            kind: f[0],
            session: f[1],
            payload: f[HEADER..].to_vec(),
        })
    }

    /// Parse the clocked-out bytes of a send command.
    pub fn decode_send(bytes: &[u8]) -> Result<Self, Error> {
        match bytes.first() {
            None => Err(Error::Truncated),
            Some(&CMD_SEND) => {
                let mut f = bytes[1..].to_vec();
                obfuscate(&mut f);
                Self::from_plain(&f)
            }
            Some(&c) => Err(Error::BadCommand(c)),
        }
    }
}

/// The data of a receive: `rx` holds the bytes clocked in after [`CMD_RECEIVE`] (the length byte, then
/// data). Returns the de-obfuscated data; a length byte above [`MAX_RECEIVE`] reads as an empty block, as
/// the programs treat it.
pub fn decode_receive(rx: &[u8]) -> Result<Vec<u8>, Error> {
    let (&n, rest) = rx.split_first().ok_or(Error::Truncated)?;
    let n = if n > MAX_RECEIVE { 0 } else { n as usize };
    if rest.len() < n {
        return Err(Error::Truncated);
    }
    let mut d = rest[..n].to_vec();
    obfuscate(&mut d);
    Ok(d)
}

/// The `AUXSPICNT` value a program writes for byte `index` of a command of `len` bytes.
pub fn spicnt_for(index: usize, len: usize) -> u16 {
    if index + 1 == len {
        SPICNT_LAST
    } else {
        SPICNT_HOLD
    }
}
