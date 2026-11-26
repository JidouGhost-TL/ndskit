//! Nintendo DS slot-2 (the GBA cartridge slot): what a DS program reads to decide which device is inserted,
//! and the pulse patterns it sends to a Rumble Pak.
//!
//! # Cartridge header (`CTRDGHeader`, 0xC0 bytes at the start of the slot-2 ROM space)
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0x00 | 4 | `startAddress` (AGB entry branch) |
//! | 0x04 | 0x9C | `nintendoLogo` |
//! | 0xA0 | 12 | `titleName` |
//! | 0xAC | 4 | `gameCode` |
//! | 0xB0 | 2 | `makerCode` |
//! | 0xB2 | 1 | `isRomCode` (`CTRDG_IS_ROM_CODE` = 0x96 for a ROM cartridge) |
//! | 0xB3 | 1 | `machineCode` |
//! | 0xB4 | 1 | `deviceType` |
//! | 0xB5 | 3 | `exLsiID` (extended LSI ID) |
//! | 0xB8 | 4 | `reserved_A` (0) |
//! | 0xBC | 1 | `softVersion` |
//! | 0xBD | 1 | `complement` |
//! | 0xBE | 2 | `moduleID` ([`ModuleId`]) |
//!
//! `CTRDGModuleID` is a `u16`: `bitID` (bits 0-7; one bit per peripheral class, negative logic: 0 = fitted,
//! `CTRDG_IsBitID`),
//! `numberID` (bits 8-12; a peripheral number, `CTRDG_IsNumberID`), two reserved bits and
//! `disableExLsiID` (bit 15: the extended LSI-ID bytes are not valid). `CTRDGModuleInfo` is what the
//! library keeps after the boot-time probe: the module ID, the extended LSI ID, `isAgbCartridge`,
//! `detectPullOut`, maker and game code.
//!
//! # Rumble Pak pulses (`VIBPulseState`, 60 bytes, all `u32` little endian)
//!
//! `pulse_num`, `rest_time`, `on_time[6]`, `off_time[6]`, `repeat_num`; times in units of 0.1 ms. The
//! hardware rules the library enforces in `VIB_StartPulse`: `1 <= pulse_num <= VIB_PULSE_NUM_MAX (6)`,
//! every used `on_time` in `1..=VIB_ON_TIME_MAX (15)`, `off_time[n] >= on_time[n]`,
//! `rest_time >= VIB_REST_TIME_MIN (15)`; `repeat_num` 0 repeats forever.
//!
//! Sources (official Nintendo material only): NitroSDK / TwlSDK `include/nitro/ctrdg/common/ctrdg_common.h`
//! (`CTRDGHeader`, `CTRDGModuleID`, `CTRDGModuleInfo`, `CTRDG_IS_ROM_CODE`, `CTRDG_AGB_ROMHEADER_SIZE`) and
//! `include/nitro/vib/vib_system.h` (`VIBPulseState` and its limits); NitroSDK `man/ctrdg/CTRDG_IsBitID.html`
//! and `CTRDG_IsNumberID.html` (bit IDs are negative logic, number IDs are compared). Which bit and number IDs a given
//! program tests is a per-program fact derived from its decompile, not part of this crate.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

/// Size of `CTRDGHeader` (`CTRDG_AGB_ROMHEADER_SIZE`).
pub const HEADER_SIZE: usize = 0xC0;
/// `CTRDG_IS_ROM_CODE`: the `isRomCode` byte of a ROM cartridge.
pub const IS_ROM_CODE: u8 = 0x96;
/// Size of the Nintendo logo field (`CTRDG_AGB_NINLOGO_SIZE`).
pub const LOGO_SIZE: usize = 0x9C;
/// Address of the slot-2 ROM space as the ARM9 sees it.
pub const SLOT2_ROM_BASE: u32 = 0x0800_0000;

/// Errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Input shorter than the structure.
    Truncated { need: usize, have: usize },
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Error::Truncated { need, have } => {
                write!(f, "truncated: need {need} bytes, have {have}")
            }
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for Error {}

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// `CTRDGModuleID`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleId {
    pub raw: u16,
}

impl ModuleId {
    pub fn from_raw(raw: u16) -> Self {
        Self { raw }
    }
    /// `bitID` (bits 0-7).
    pub fn bit_id(self) -> u8 {
        self.raw as u8
    }
    /// `numberID` (bits 8-12).
    pub fn number_id(self) -> u8 {
        ((self.raw >> 8) & 0x1F) as u8
    }
    /// The two reserved bits (13-14).
    pub fn reserved(self) -> u8 {
        ((self.raw >> 13) & 3) as u8
    }
    /// `disableExLsiID` (bit 15).
    pub fn disable_ex_lsi_id(self) -> bool {
        self.raw & 0x8000 != 0
    }
    /// Whether the peripheral(s) of `bits` are present. Bit IDs are negative logic (man
    /// `CTRDG_IsBitID`: a bit is 0 when its peripheral is fitted, 1 when it is not).
    pub fn has_bits(self, bits: u8) -> bool {
        bits != 0 && self.bit_id() & bits == 0
    }
    /// What `CTRDG_IsNumberID(n)` tests: `numberID == n`.
    pub fn is_number(self, n: u8) -> bool {
        self.number_id() == n & 0x1F
    }
}

/// `CTRDGHeader`: the first 0xC0 bytes of the slot-2 ROM space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CtrdgHeader {
    pub start_address: u32,
    pub nintendo_logo: [u8; LOGO_SIZE],
    pub title_name: [u8; 12],
    pub game_code: [u8; 4],
    pub maker_code: [u8; 2],
    pub is_rom_code: u8,
    pub machine_code: u8,
    pub device_type: u8,
    pub ex_lsi_id: [u8; 3],
    pub reserved_a: [u8; 4],
    pub soft_version: u8,
    pub complement: u8,
    pub module_id: ModuleId,
}

impl CtrdgHeader {
    /// Parse from the start of `b` (at least [`HEADER_SIZE`] bytes).
    pub fn parse(b: &[u8]) -> Result<Self, Error> {
        if b.len() < HEADER_SIZE {
            return Err(Error::Truncated {
                need: HEADER_SIZE,
                have: b.len(),
            });
        }
        let mut logo = [0u8; LOGO_SIZE];
        logo.copy_from_slice(&b[4..4 + LOGO_SIZE]);
        let arr = |o: usize, n: usize| -> [u8; 12] {
            let mut a = [0u8; 12];
            a[..n].copy_from_slice(&b[o..o + n]);
            a
        };
        let t = arr(0xA0, 12);
        let g = arr(0xAC, 4);
        let m = arr(0xB0, 2);
        let x = arr(0xB5, 3);
        let r = arr(0xB8, 4);
        Ok(Self {
            start_address: u32le(b, 0),
            nintendo_logo: logo,
            title_name: t,
            game_code: [g[0], g[1], g[2], g[3]],
            maker_code: [m[0], m[1]],
            is_rom_code: b[0xB2],
            machine_code: b[0xB3],
            device_type: b[0xB4],
            ex_lsi_id: [x[0], x[1], x[2]],
            reserved_a: [r[0], r[1], r[2], r[3]],
            soft_version: b[0xBC],
            complement: b[0xBD],
            module_id: ModuleId::from_raw(u16le(b, 0xBE)),
        })
    }

    /// Serialize back to the 0xC0-byte layout.
    pub fn to_bytes(&self) -> [u8; HEADER_SIZE] {
        let mut o = [0u8; HEADER_SIZE];
        o[0..4].copy_from_slice(&self.start_address.to_le_bytes());
        o[4..4 + LOGO_SIZE].copy_from_slice(&self.nintendo_logo);
        o[0xA0..0xAC].copy_from_slice(&self.title_name);
        o[0xAC..0xB0].copy_from_slice(&self.game_code);
        o[0xB0..0xB2].copy_from_slice(&self.maker_code);
        o[0xB2] = self.is_rom_code;
        o[0xB3] = self.machine_code;
        o[0xB4] = self.device_type;
        o[0xB5..0xB8].copy_from_slice(&self.ex_lsi_id);
        o[0xB8..0xBC].copy_from_slice(&self.reserved_a);
        o[0xBC] = self.soft_version;
        o[0xBD] = self.complement;
        o[0xBE..0xC0].copy_from_slice(&self.module_id.raw.to_le_bytes());
        o
    }

    /// `isRomCode == CTRDG_IS_ROM_CODE`.
    pub fn is_rom_cartridge(&self) -> bool {
        self.is_rom_code == IS_ROM_CODE
    }

    /// Whether the logo equals `reference` (the program compares it with the copy at
    /// `CTRDG_SYSROM9_NINLOGO_ADR`; the reference bytes are supplied by the caller).
    pub fn logo_matches(&self, reference: &[u8]) -> bool {
        reference.len() == LOGO_SIZE && self.nintendo_logo[..] == *reference
    }

    /// The `exLsiID` bytes unless `disableExLsiID` marks them invalid.
    pub fn valid_ex_lsi_id(&self) -> Option<[u8; 3]> {
        (!self.module_id.disable_ex_lsi_id()).then_some(self.ex_lsi_id)
    }
}

/// `VIB_PULSE_NUM_MAX`.
pub const VIB_PULSE_NUM_MAX: usize = 6;
/// `VIB_ON_TIME_MAX` (0.1 ms units).
pub const VIB_ON_TIME_MAX: u32 = 15;
/// `VIB_REST_TIME_MIN` (0.1 ms units).
pub const VIB_REST_TIME_MIN: u32 = 15;
/// Size of `VIBPulseState`.
pub const PULSE_STATE_SIZE: usize = 60;

/// `VIBPulseState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PulseState {
    pub pulse_num: u32,
    pub rest_time: u32,
    pub on_time: [u32; VIB_PULSE_NUM_MAX],
    pub off_time: [u32; VIB_PULSE_NUM_MAX],
    pub repeat_num: u32,
}

/// A broken `VIB_StartPulse` rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PulseRule {
    PulseNum,
    OnTime(usize),
    OffTimeBelowOnTime(usize),
    RestTime,
}

impl PulseState {
    pub fn parse(b: &[u8]) -> Result<Self, Error> {
        if b.len() < PULSE_STATE_SIZE {
            return Err(Error::Truncated {
                need: PULSE_STATE_SIZE,
                have: b.len(),
            });
        }
        let w = |i: usize| u32le(b, 4 * i);
        let mut on = [0u32; VIB_PULSE_NUM_MAX];
        let mut off = [0u32; VIB_PULSE_NUM_MAX];
        for i in 0..VIB_PULSE_NUM_MAX {
            on[i] = w(2 + i);
            off[i] = w(8 + i);
        }
        Ok(Self {
            pulse_num: w(0),
            rest_time: w(1),
            on_time: on,
            off_time: off,
            repeat_num: w(14),
        })
    }

    pub fn to_bytes(&self) -> [u8; PULSE_STATE_SIZE] {
        let mut o = [0u8; PULSE_STATE_SIZE];
        let mut put = |i: usize, v: u32| o[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        put(0, self.pulse_num);
        put(1, self.rest_time);
        for i in 0..VIB_PULSE_NUM_MAX {
            put(2 + i, self.on_time[i]);
            put(8 + i, self.off_time[i]);
        }
        put(14, self.repeat_num);
        o
    }

    /// The first rule `VIB_StartPulse` would reject, or `None` when the pattern is valid.
    pub fn check(&self) -> Option<PulseRule> {
        let n = self.pulse_num as usize;
        if n == 0 || n > VIB_PULSE_NUM_MAX {
            return Some(PulseRule::PulseNum);
        }
        for i in 0..n {
            if self.on_time[i] == 0 || self.on_time[i] > VIB_ON_TIME_MAX {
                return Some(PulseRule::OnTime(i));
            }
            if self.off_time[i] < self.on_time[i] {
                return Some(PulseRule::OffTimeBelowOnTime(i));
            }
        }
        if self.rest_time < VIB_REST_TIME_MIN {
            return Some(PulseRule::RestTime);
        }
        None
    }

    /// Length of one pulse set including the rest, in 0.1 ms units (valid patterns only).
    pub fn period(&self) -> Option<u32> {
        if self.check().is_some() {
            return None;
        }
        let n = self.pulse_num as usize;
        Some(
            (0..n)
                .map(|i| self.on_time[i] + self.off_time[i])
                .sum::<u32>()
                + self.rest_time,
        )
    }

    /// Motor duty in permille over one pulse set (valid patterns only).
    pub fn duty_permille(&self) -> Option<u32> {
        let p = self.period()?;
        let on: u32 = self.on_time[..self.pulse_num as usize].iter().sum();
        Some(on * 1000 / p)
    }
}
