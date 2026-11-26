//! Nintendo DS local-wireless records: what a host hands the wireless manager (WM) and what it
//! advertises in its beacon.
//!
//! Every layout here is a fixed-size little-endian record taken from the official NitroSDK headers
//! (structs only):
//!
//! * `nitro/wm/common/wm.h`: `WMParentParam` (64 bytes, the argument of `WM_SetParentParameter`),
//!   `WMGameInfo` (the beacon's game-info element: a 16-byte system part, then up to 112 bytes of
//!   user data), the `WM_ATTR_FLAG_*` attribute bits, `WM_GAMEINFO_MAGIC_NUMBER`/`VERSION_NUMBER`/
//!   `PLATFORM_ID_*`, the `WMApiid` request numbers and the `WMScanParam`/`WMScanExParam` scan blocks.
//! * `nitro/mb/mb.h` and `mb_gameinfo.h`: `MBUserInfo` (22 bytes), `MBIconInfo` (544 bytes),
//!   `MBGameInfoFixed`, `MBCommRequestData`.
//! * TwlSDK `nitro/wxc/common.h` and `protocol.h`: the chance-encounter GGID bit and `WXCBlockHeader`.
//!
//! What is *derived* rather than official (from DeSmuME captures of retail hosts, see the module
//! docs): the WM request buffer a host passes to the ARM7 through the PXI FIFO (tag `WM` = 10 in
//! `nitro/pxi/common/fifo.h`) starts with the `WMApiid` as a little-endian `u16`; [`Request`] reads that
//! header and keeps the rest as opaque words.
//!
//! All parsers are total: a short or malformed input is an [`Error`], never a panic, and every
//! record writes back byte-identically ([`ParentParam::to_bytes`], [`GameInfo::to_bytes`], ...).
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::vec::Vec;
use core::fmt;

/// A parse error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The input is shorter than the record.
    Short {
        what: &'static str,
        need: usize,
        have: usize,
    },
    /// A field holds a value the record does not allow.
    Invalid { what: &'static str, value: u32 },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Short { what, need, have } => {
                write!(f, "{what}: need {need} bytes, have {have}")
            }
            Error::Invalid { what, value } => write!(f, "{what}: invalid value {value:#x}"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for Error {}

pub type Result<T> = core::result::Result<T, Error>;

fn need(what: &'static str, b: &[u8], n: usize) -> Result<()> {
    if b.len() < n {
        Err(Error::Short {
            what,
            need: n,
            have: b.len(),
        })
    } else {
        Ok(())
    }
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn put16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}

fn put32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}

/// `WM_SIZE_USERNAME` (bytes).
pub const WM_SIZE_USERNAME: usize = 8;
/// `WM_SIZE_GAMENAME` (bytes).
pub const WM_SIZE_GAMENAME: usize = 16;
/// `WM_SIZE_USER_GAMEINFO`: the largest user area of a beacon game-info element.
pub const WM_SIZE_USER_GAMEINFO: usize = 112;
/// `WM_SIZE_SYSTEM_GAMEINFO`: the system part of `WMGameInfo` (up to and including the max sizes).
pub const WM_SIZE_SYSTEM_GAMEINFO: usize = 16;
/// `WM_GAMEINFO_MAGIC_NUMBER`.
pub const WM_GAMEINFO_MAGIC_NUMBER: u16 = 0x0001;
/// `WM_GAMEINFO_VERSION_NUMBER`.
pub const WM_GAMEINFO_VERSION_NUMBER: u8 = 1;
/// `WM_GAMEINFO_PLATFORM_ID_NITRO`.
pub const WM_GAMEINFO_PLATFORM_ID_NITRO: u8 = 0;
/// `WM_GAMEINFO_PLATFORM_ID_REVOLUTION`.
pub const WM_GAMEINFO_PLATFORM_ID_REVOLUTION: u8 = 8;
/// `WM_ATTR_FLAG_ENTRY` .. `WM_ATTR_FLAG_CS`.
pub const WM_ATTR_FLAG_ENTRY: u8 = 1 << 0;
pub const WM_ATTR_FLAG_MB: u8 = 1 << 1;
pub const WM_ATTR_FLAG_KS: u8 = 1 << 2;
pub const WM_ATTR_FLAG_CS: u8 = 1 << 3;
/// `WM_NUM_MAX_CHILD`.
pub const WM_NUM_MAX_CHILD: u16 = 15;

/// `WMParentParam`: the 64-byte parent configuration passed to `WM_SetParentParameter`.
///
/// | off | size | field |
/// |---|---|---|
/// | 0x00 | 4 | `userGameInfo` (an ARM9 address; kept as a number) |
/// | 0x04 | 2 | `userGameInfoLength` |
/// | 0x06 | 2 | `padding` |
/// | 0x08 | 4 | `ggid` |
/// | 0x0C | 2 | `tgid` |
/// | 0x0E | 2 | `entryFlag` |
/// | 0x10 | 2 | `maxEntry` |
/// | 0x12 | 2 | `multiBootFlag` |
/// | 0x14 | 2 | `KS_Flag` |
/// | 0x16 | 2 | `CS_Flag` |
/// | 0x18 | 2 | `beaconPeriod` (ms) |
/// | 0x1A | 8 | `rsv1` (`WM_SIZE_USERNAME`) |
/// | 0x22 | 16 | `rsv2` (`WM_SIZE_GAMENAME`) |
/// | 0x32 | 2 | `channel` |
/// | 0x34 | 2 | `parentMaxSize` |
/// | 0x36 | 2 | `childMaxSize` |
/// | 0x38 | 8 | `rsv[4]` |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentParam {
    pub user_game_info_addr: u32,
    pub user_game_info_length: u16,
    pub padding: u16,
    pub ggid: u32,
    pub tgid: u16,
    pub entry_flag: u16,
    pub max_entry: u16,
    pub multi_boot_flag: u16,
    pub ks_flag: u16,
    pub cs_flag: u16,
    pub beacon_period: u16,
    pub rsv1: [u8; WM_SIZE_USERNAME],
    pub rsv2: [u8; WM_SIZE_GAMENAME],
    pub channel: u16,
    pub parent_max_size: u16,
    pub child_max_size: u16,
    pub rsv: [u8; 8],
}

impl ParentParam {
    pub const SIZE: usize = 64;

    pub fn parse(b: &[u8]) -> Result<Self> {
        need("WMParentParam", b, Self::SIZE)?;
        let mut rsv1 = [0u8; WM_SIZE_USERNAME];
        rsv1.copy_from_slice(&b[0x1A..0x22]);
        let mut rsv2 = [0u8; WM_SIZE_GAMENAME];
        rsv2.copy_from_slice(&b[0x22..0x32]);
        let mut rsv = [0u8; 8];
        rsv.copy_from_slice(&b[0x38..0x40]);
        Ok(Self {
            user_game_info_addr: u32_at(b, 0),
            user_game_info_length: u16_at(b, 4),
            padding: u16_at(b, 6),
            ggid: u32_at(b, 8),
            tgid: u16_at(b, 0x0C),
            entry_flag: u16_at(b, 0x0E),
            max_entry: u16_at(b, 0x10),
            multi_boot_flag: u16_at(b, 0x12),
            ks_flag: u16_at(b, 0x14),
            cs_flag: u16_at(b, 0x16),
            beacon_period: u16_at(b, 0x18),
            rsv1,
            rsv2,
            channel: u16_at(b, 0x32),
            parent_max_size: u16_at(b, 0x34),
            child_max_size: u16_at(b, 0x36),
            rsv,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(Self::SIZE);
        put32(&mut v, self.user_game_info_addr);
        put16(&mut v, self.user_game_info_length);
        put16(&mut v, self.padding);
        put32(&mut v, self.ggid);
        for x in [
            self.tgid,
            self.entry_flag,
            self.max_entry,
            self.multi_boot_flag,
            self.ks_flag,
            self.cs_flag,
            self.beacon_period,
        ] {
            put16(&mut v, x);
        }
        v.extend_from_slice(&self.rsv1);
        v.extend_from_slice(&self.rsv2);
        for x in [self.channel, self.parent_max_size, self.child_max_size] {
            put16(&mut v, x);
        }
        v.extend_from_slice(&self.rsv);
        v
    }

    /// The beacon attribute byte this parameter block implies (`WM_ATTR_FLAG_*`).
    pub fn attribute(&self) -> u8 {
        let mut a = 0;
        if self.entry_flag != 0 {
            a |= WM_ATTR_FLAG_ENTRY;
        }
        if self.multi_boot_flag != 0 {
            a |= WM_ATTR_FLAG_MB;
        }
        if self.ks_flag != 0 {
            a |= WM_ATTR_FLAG_KS;
        }
        if self.cs_flag != 0 {
            a |= WM_ATTR_FLAG_CS;
        }
        a
    }

    /// Range checks the official field comments state (flags are 0/1, at most 15 children).
    pub fn check(&self) -> Result<()> {
        for (what, v) in [
            ("entryFlag", self.entry_flag),
            ("multiBootFlag", self.multi_boot_flag),
            ("KS_Flag", self.ks_flag),
            ("CS_Flag", self.cs_flag),
        ] {
            if v > 1 {
                return Err(Error::Invalid {
                    what,
                    value: v as u32,
                });
            }
        }
        if self.max_entry > WM_NUM_MAX_CHILD {
            return Err(Error::Invalid {
                what: "maxEntry",
                value: self.max_entry as u32,
            });
        }
        if self.user_game_info_length as usize > WM_SIZE_USER_GAMEINFO {
            return Err(Error::Invalid {
                what: "userGameInfoLength",
                value: self.user_game_info_length as u32,
            });
        }
        Ok(())
    }
}

/// `WMGameInfo`: the game-info element a parent's beacon carries (and a child's scan returns in
/// `WMBssDesc::gameInfo`). 16 system bytes, then `userGameInfoLength` bytes of user data.
///
/// | off | size | field |
/// |---|---|---|
/// | 0x00 | 2 | `magicNumber` (== 0x0001) |
/// | 0x02 | 1 | `ver` (1) |
/// | 0x03 | 1 | `platform` (DS 0, Wii 8) |
/// | 0x04 | 4 | `ggid` |
/// | 0x08 | 2 | `tgid` |
/// | 0x0A | 1 | `userGameInfoLength` |
/// | 0x0B | 1 | `attribute` (`WM_ATTR_FLAG_*`) |
/// | 0x0C | 2 | `parentMaxSize` |
/// | 0x0E | 2 | `childMaxSize` |
/// | 0x10 | <=112 | `userGameInfo` |
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameInfo {
    pub magic: u16,
    pub ver: u8,
    pub platform: u8,
    pub ggid: u32,
    pub tgid: u16,
    pub attribute: u8,
    pub parent_max_size: u16,
    pub child_max_size: u16,
    pub user: Vec<u8>,
}

impl GameInfo {
    pub fn parse(b: &[u8]) -> Result<Self> {
        need("WMGameInfo", b, WM_SIZE_SYSTEM_GAMEINFO)?;
        let ulen = b[0x0A] as usize;
        if ulen > WM_SIZE_USER_GAMEINFO {
            return Err(Error::Invalid {
                what: "userGameInfoLength",
                value: ulen as u32,
            });
        }
        need("WMGameInfo user area", b, WM_SIZE_SYSTEM_GAMEINFO + ulen)?;
        Ok(Self {
            magic: u16_at(b, 0),
            ver: b[2],
            platform: b[3],
            ggid: u32_at(b, 4),
            tgid: u16_at(b, 8),
            attribute: b[0x0B],
            parent_max_size: u16_at(b, 0x0C),
            child_max_size: u16_at(b, 0x0E),
            user: b[0x10..0x10 + ulen].to_vec(),
        })
    }

    /// The validity test of the official `WM_IsValidGameInfo` description: DS magic number and a
    /// known version.
    pub fn is_valid(&self) -> bool {
        self.magic == WM_GAMEINFO_MAGIC_NUMBER && self.ver == WM_GAMEINFO_VERSION_NUMBER
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(WM_SIZE_SYSTEM_GAMEINFO + self.user.len());
        put16(&mut v, self.magic);
        v.push(self.ver);
        v.push(self.platform);
        put32(&mut v, self.ggid);
        put16(&mut v, self.tgid);
        v.push(self.user.len() as u8);
        v.push(self.attribute);
        put16(&mut v, self.parent_max_size);
        put16(&mut v, self.child_max_size);
        v.extend_from_slice(&self.user);
        v
    }

    /// The element a parent with these parameters and this user data advertises.
    pub fn from_parent(p: &ParentParam, user: &[u8]) -> Self {
        Self {
            magic: WM_GAMEINFO_MAGIC_NUMBER,
            ver: WM_GAMEINFO_VERSION_NUMBER,
            platform: WM_GAMEINFO_PLATFORM_ID_NITRO,
            ggid: p.ggid,
            tgid: p.tgid,
            attribute: p.attribute(),
            parent_max_size: p.parent_max_size,
            child_max_size: p.child_max_size,
            user: user.to_vec(),
        }
    }
}

/// `WMApiid` (`nitro/wm/common/wm.h`): the request numbers of the ARM9 WM API.
pub fn api_name(id: u16) -> Option<&'static str> {
    const N: [&str; 46] = [
        "INITIALIZE",
        "RESET",
        "END",
        "ENABLE",
        "DISABLE",
        "POWER_ON",
        "POWER_OFF",
        "SET_P_PARAM",
        "START_PARENT",
        "END_PARENT",
        "START_SCAN",
        "END_SCAN",
        "START_CONNECT",
        "DISCONNECT",
        "START_MP",
        "SET_MP_DATA",
        "END_MP",
        "START_DCF",
        "SET_DCF_DATA",
        "END_DCF",
        "SET_WEPKEY",
        "START_KS",
        "END_KS",
        "GET_KEYSET",
        "SET_GAMEINFO",
        "SET_BEACON_IND",
        "START_TESTMODE",
        "STOP_TESTMODE",
        "VALARM_MP",
        "SET_LIFETIME",
        "MEASURE_CHANNEL",
        "INIT_W_COUNTER",
        "GET_W_COUNTER",
        "SET_ENTRY",
        "AUTO_DEAUTH",
        "SET_MP_PARAMETER",
        "SET_BEACON_PERIOD",
        "AUTO_DISCONNECT",
        "START_SCAN_EX",
        "SET_WEPKEY_EX",
        "SET_PS_MODE",
        "START_TESTRXMODE",
        "STOP_TESTRXMODE",
        "KICK_MP_PARENT",
        "KICK_MP_CHILD",
        "KICK_MP_RESUME",
    ];
    match id {
        0..=45 => Some(N[id as usize]),
        128 => Some("INDICATION"),
        129 => Some("PORT_SEND"),
        130 => Some("PORT_RECV"),
        131 => Some("READ_STATUS"),
        255 => Some("UNKNOWN"),
        _ => None,
    }
}

/// A WM request buffer as the ARM9 hands it to the ARM7 (PXI FIFO tag `WM`).
///
/// Derived from captures, not from an official struct: `u16 apiid`, then the request's arguments
/// as half-words/words. For the requests seen in captures the half-words after `apiid` carry the
/// official prototype's scalar arguments in order (e.g. `MEASURE_CHANNEL`: `ccaMode`,
/// `edThreshold`, `channel`, `measureTime`), and `SET_P_PARAM` carries the address of the
/// `WMParentParam` copy at offset 4. Everything after `apiid` is kept verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub apiid: u16,
    pub body: Vec<u8>,
}

impl Request {
    pub fn parse(b: &[u8]) -> Result<Self> {
        need("WM request", b, 4)?;
        let apiid = u16_at(b, 0);
        if api_name(apiid).is_none() {
            return Err(Error::Invalid {
                what: "WMApiid",
                value: apiid as u32,
            });
        }
        Ok(Self {
            apiid,
            body: b[2..].to_vec(),
        })
    }

    pub fn name(&self) -> &'static str {
        api_name(self.apiid).unwrap_or("?")
    }

    /// Half-word `i` after `apiid`.
    pub fn half(&self, i: usize) -> Option<u16> {
        let o = 2 * i;
        (o + 2 <= self.body.len()).then(|| u16_at(&self.body, o))
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(2 + self.body.len());
        put16(&mut v, self.apiid);
        v.extend_from_slice(&self.body);
        v
    }
}

/// `WMScanParam` (32 bytes): `scanBuf` (address), `channel`, `maxChannelTime`, `bssid[6]`, `rsv[9]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanParam {
    pub scan_buf_addr: u32,
    pub channel: u16,
    pub max_channel_time: u16,
    pub bssid: [u8; 6],
    pub rsv: [u8; 18],
}

impl ScanParam {
    pub const SIZE: usize = 32;

    pub fn parse(b: &[u8]) -> Result<Self> {
        need("WMScanParam", b, Self::SIZE)?;
        let mut bssid = [0u8; 6];
        bssid.copy_from_slice(&b[8..14]);
        let mut rsv = [0u8; 18];
        rsv.copy_from_slice(&b[14..32]);
        Ok(Self {
            scan_buf_addr: u32_at(b, 0),
            channel: u16_at(b, 4),
            max_channel_time: u16_at(b, 6),
            bssid,
            rsv,
        })
    }

    /// `bssid` all 0xFF: every parent is a target.
    pub fn any_parent(&self) -> bool {
        self.bssid == [0xFF; 6]
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(Self::SIZE);
        put32(&mut v, self.scan_buf_addr);
        put16(&mut v, self.channel);
        put16(&mut v, self.max_channel_time);
        v.extend_from_slice(&self.bssid);
        v.extend_from_slice(&self.rsv);
        v
    }
}

/// `MB_USER_NAME_LENGTH` (UTF-16 units).
pub const MB_USER_NAME_LENGTH: usize = 10;
/// `MB_GAME_NAME_LENGTH` / `MB_GAME_INTRO_LENGTH` (UTF-16 units).
pub const MB_GAME_NAME_LENGTH: usize = 48;
pub const MB_GAME_INTRO_LENGTH: usize = 96;
/// `MB_MEMBER_MAX_NUM`.
pub const MB_MEMBER_MAX_NUM: usize = 15;

/// `MBUserInfo` (22 bytes): `favoriteColor:4`, `playerNo:4`, `nameLength`, `name[10]` (UTF-16LE).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserInfo {
    pub favorite_color: u8,
    pub player_no: u8,
    pub name_length: u8,
    pub name: [u16; MB_USER_NAME_LENGTH],
}

impl UserInfo {
    pub const SIZE: usize = 22;

    pub fn parse(b: &[u8]) -> Result<Self> {
        need("MBUserInfo", b, Self::SIZE)?;
        let mut name = [0u16; MB_USER_NAME_LENGTH];
        for (i, n) in name.iter_mut().enumerate() {
            *n = u16_at(b, 2 + 2 * i);
        }
        // bitfield order: the first-declared field takes the low bits (CodeWarrior ARM, little endian)
        Ok(Self {
            favorite_color: b[0] & 0x0F,
            player_no: b[0] >> 4,
            name_length: b[1],
            name,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(Self::SIZE);
        v.push((self.favorite_color & 0x0F) | (self.player_no << 4));
        v.push(self.name_length);
        for n in self.name {
            put16(&mut v, n);
        }
        v
    }

    /// The nickname, `nameLength` units, lossy UTF-16.
    #[cfg(feature = "std")]
    pub fn name_string(&self) -> String {
        let n = (self.name_length as usize).min(MB_USER_NAME_LENGTH);
        String::from_utf16_lossy(&self.name[..n])
    }
}

/// `MBGameInfoFixed`: icon (palette 16 x BGR555 + 32x32 4bpp), parent user, `maxPlayerNum`,
/// `pad[1]`, `gameName[48]`, `gameIntroduction[96]` (UTF-16LE) = 856 bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameInfoFixed {
    pub palette: [u16; 16],
    pub icon: Vec<u8>,
    pub parent: UserInfo,
    pub max_player_num: u8,
    pub pad: u8,
    pub game_name: Vec<u16>,
    pub game_intro: Vec<u16>,
}

impl GameInfoFixed {
    pub const ICON_SIZE: usize = 32 + 512;
    pub const SIZE: usize =
        Self::ICON_SIZE + UserInfo::SIZE + 2 + 2 * MB_GAME_NAME_LENGTH + 2 * MB_GAME_INTRO_LENGTH;

    pub fn parse(b: &[u8]) -> Result<Self> {
        need("MBGameInfoFixed", b, Self::SIZE)?;
        let mut palette = [0u16; 16];
        for (i, p) in palette.iter_mut().enumerate() {
            *p = u16_at(b, 2 * i);
        }
        let icon = b[32..Self::ICON_SIZE].to_vec();
        let o = Self::ICON_SIZE;
        let parent = UserInfo::parse(&b[o..])?;
        let o = o + UserInfo::SIZE;
        let (max_player_num, pad) = (b[o], b[o + 1]);
        let o = o + 2;
        let game_name = (0..MB_GAME_NAME_LENGTH)
            .map(|i| u16_at(b, o + 2 * i))
            .collect();
        let o = o + 2 * MB_GAME_NAME_LENGTH;
        let game_intro = (0..MB_GAME_INTRO_LENGTH)
            .map(|i| u16_at(b, o + 2 * i))
            .collect();
        Ok(Self {
            palette,
            icon,
            parent,
            max_player_num,
            pad,
            game_name,
            game_intro,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(Self::SIZE);
        for p in self.palette {
            put16(&mut v, p);
        }
        v.extend_from_slice(&self.icon);
        v.extend(self.parent.to_bytes());
        v.push(self.max_player_num);
        v.push(self.pad);
        for c in self.game_name.iter().chain(self.game_intro.iter()) {
            put16(&mut v, *c);
        }
        v
    }
}

/// `MBCommRequestData` (a child's entry request): `ggid`, `MBUserInfo`, `version`, `fileid`, `pad[3]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommRequest {
    pub ggid: u32,
    pub user: UserInfo,
    pub version: u16,
    pub fileid: u8,
    pub pad: [u8; 3],
}

impl CommRequest {
    pub const SIZE: usize = 4 + UserInfo::SIZE + 2 + 1 + 3;

    pub fn parse(b: &[u8]) -> Result<Self> {
        need("MBCommRequestData", b, Self::SIZE)?;
        Ok(Self {
            ggid: u32_at(b, 0),
            user: UserInfo::parse(&b[4..])?,
            version: u16_at(b, 26),
            fileid: b[28],
            pad: [b[29], b[30], b[31]],
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(Self::SIZE);
        put32(&mut v, self.ggid);
        v.extend(self.user.to_bytes());
        put16(&mut v, self.version);
        v.push(self.fileid);
        v.extend_from_slice(&self.pad);
        v
    }
}

/// `WXC_GGID_COMMON_BIT`: a chance-encounter (WXC) GGID shared by every title of a common protocol.
pub const WXC_GGID_COMMON_BIT: u32 = 0x8000_0000;
/// `WXC_GGID_COMMON_PARENT`.
pub const WXC_GGID_COMMON_PARENT: u32 = WXC_GGID_COMMON_BIT | 0x0040_0120;

/// `WXC_IsCommonGgid`.
pub fn wxc_is_common_ggid(ggid: u32) -> bool {
    ggid & WXC_GGID_COMMON_BIT != 0
}

/// `WXCBlockInfo { u8 phase; u8 command; u16 index; }` x 2 (`req`, `ack`) = `WXCBlockHeader`, 8 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WxcBlockInfo {
    pub phase: u8,
    pub command: u8,
    pub index: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WxcBlockHeader {
    pub req: WxcBlockInfo,
    pub ack: WxcBlockInfo,
}

impl WxcBlockHeader {
    pub const SIZE: usize = 8;

    pub fn parse(b: &[u8]) -> Result<Self> {
        need("WXCBlockHeader", b, Self::SIZE)?;
        let info = |o: usize| WxcBlockInfo {
            phase: b[o],
            command: b[o + 1],
            index: u16_at(b, o + 2),
        };
        let h = Self {
            req: info(0),
            ack: info(4),
        };
        for c in [h.req.command, h.ack.command] {
            if c > 5 {
                return Err(Error::Invalid {
                    what: "WXC_BLOCK_COMMAND",
                    value: c as u32,
                });
            }
        }
        Ok(h)
    }

    pub fn to_bytes(&self) -> [u8; 8] {
        let mut o = [0u8; 8];
        for (i, x) in [self.req, self.ack].iter().enumerate() {
            o[4 * i] = x.phase;
            o[4 * i + 1] = x.command;
            o[4 * i + 2..4 * i + 4].copy_from_slice(&x.index.to_le_bytes());
        }
        o
    }
}

/// The date window a distribution cartridge keeps in its 8-byte limit record:
/// `{ u16 start_year (two-digit); u8 month; u8 day; u16 end_year; u8 month; u8 day }`, both ends
/// inclusive. Derived from the cartridges' own decompiled date check (it compares the RTC's
/// `RTCDate` year, month and day field by field against these bytes) and confirmed in DeSmuME
/// with dates on and around both edges; not an official record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DistDate {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateWindow {
    pub start: DistDate,
    pub end: DistDate,
}

impl DateWindow {
    pub const SIZE: usize = 8;

    pub fn parse(b: &[u8]) -> Result<Self> {
        need("date window", b, Self::SIZE)?;
        let d = |o: usize| DistDate {
            year: u16_at(b, o),
            month: b[o + 2],
            day: b[o + 3],
        };
        let w = Self {
            start: d(0),
            end: d(4),
        };
        for x in [w.start, w.end] {
            if x.year > 99 || !(1..=12).contains(&x.month) || !(1..=31).contains(&x.day) {
                return Err(Error::Invalid {
                    what: "date",
                    value: u32::from_le_bytes([x.day, x.month, x.year as u8, 0]),
                });
            }
        }
        if w.end < w.start {
            return Err(Error::Invalid {
                what: "window order",
                value: 0,
            });
        }
        Ok(w)
    }

    /// The cartridge's own test: open when start <= date <= end (two-digit year, month, day).
    pub fn is_open(&self, date: DistDate) -> bool {
        self.start <= date && date <= self.end
    }

    pub fn to_bytes(&self) -> [u8; 8] {
        let mut o = [0u8; 8];
        for (i, x) in [self.start, self.end].iter().enumerate() {
            o[4 * i..4 * i + 2].copy_from_slice(&x.year.to_le_bytes());
            o[4 * i + 2] = x.month;
            o[4 * i + 3] = x.day;
        }
        o
    }
}

/// Nintendo's OUI in the vendor-specific (0xDD) element of a DS parent's 802.11 beacon.
pub const NINTENDO_OUI: [u8; 3] = [0x00, 0x09, 0xBF];

/// The vendor-specific element of a DS parent's beacon, as captured over the air from retail hosts.
///
/// Derived (captures, not an official struct): `OUI 00:09:BF`, one byte (0 in every capture), two
/// half-words (`a`, `b`), then the official `WMGameInfo` system part and its user area. In captures
/// the `WMGameInfo` fields equal the host's `WMParentParam` (`ggid`, max sizes) and attribute flags,
/// with two observed differences recorded as they are: the byte the 4.2 header names `ver` is 0, and
/// the `tgid` half-word carries the parent's tgid with high bits set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorElement {
    pub oui_type: u8,
    pub a: u16,
    pub b: u16,
    pub game_info: GameInfo,
}

impl VendorElement {
    pub const PREFIX: usize = 8;

    /// Parse the element body (after the element id and length bytes).
    pub fn parse(body: &[u8]) -> Result<Self> {
        need(
            "vendor element",
            body,
            Self::PREFIX + WM_SIZE_SYSTEM_GAMEINFO,
        )?;
        if body[..3] != NINTENDO_OUI {
            return Err(Error::Invalid {
                what: "OUI",
                value: u32::from_be_bytes([0, body[0], body[1], body[2]]),
            });
        }
        let game_info = GameInfo::parse(&body[Self::PREFIX..])?;
        Ok(Self {
            oui_type: body[3],
            a: u16_at(body, 4),
            b: u16_at(body, 6),
            game_info,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = NINTENDO_OUI.to_vec();
        v.push(self.oui_type);
        put16(&mut v, self.a);
        put16(&mut v, self.b);
        v.extend(self.game_info.to_bytes());
        v
    }
}

/// Find the Nintendo vendor element in a raw 802.11 beacon frame (24-byte header, 12 fixed bytes,
/// then elements) and return its body.
pub fn beacon_vendor_body(frame: &[u8]) -> Option<&[u8]> {
    let mut o = 24 + 12;
    while o + 2 <= frame.len() {
        let (id, len) = (frame[o], frame[o + 1] as usize);
        let body = frame.get(o + 2..o + 2 + len)?;
        if id == 0xDD && body.len() >= 3 && body[..3] == NINTENDO_OUI {
            return Some(body);
        }
        o += 2 + len;
    }
    None
}

/// One Download Play (MB) beacon fragment: the 112-byte user area of an MB parent's game info.
///
/// Derived from captures of retail Download Play hosts and checked on every captured fragment:
///
/// | off | size | field |
/// |---|---|---|
/// | 0x00 | 4 | `head` (0 in every capture) |
/// | 0x04 | 1 | `data_attr`: the official `MBBeaconDataAttr` (0 `FIXED_NORMAL`, 1 `FIXED_NO_ICON`, 2 `VOLAT`) |
/// | 0x05 | 2 | `seq` (0 in every capture; sequence-number candidates) |
/// | 0x07 | 1 | `beacon_no`: running beacon number |
/// | 0x08 | 2 | `sum`: ones' complement of the 16-bit little-endian sum of bytes 0x0A..0x70 |
/// | 0x0A | 1 | `index`: fragment number within its attribute |
/// | 0x0B | 1 | `count`: fragments of the fixed data |
/// | 0x0C | 1 | `len`: data bytes in this fragment |
/// | 0x0D | 1 | `pad` |
/// | 0x0E | <=98 | data |
///
/// The `FIXED_NORMAL` fragments, ordered by `index`, concatenate to exactly one official
/// `MBGameInfoFixed` (856 bytes): see [`reassemble_fixed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MbBeacon {
    pub head: [u8; 4],
    pub data_attr: u8,
    pub seq: [u8; 2],
    pub beacon_no: u8,
    pub sum: u16,
    pub index: u8,
    pub count: u8,
    pub pad: u8,
    pub data: Vec<u8>,
    /// Bytes after the data up to the end of the user area (zero in captures).
    pub tail: Vec<u8>,
}

/// `MB_BEACON_DATA_ATTR_*`.
pub const MB_BEACON_DATA_ATTR_FIXED_NORMAL: u8 = 0;
pub const MB_BEACON_DATA_ATTR_FIXED_NO_ICON: u8 = 1;
pub const MB_BEACON_DATA_ATTR_VOLAT: u8 = 2;

/// Ones' complement of the folded 16-bit little-endian sum (an odd tail byte is the low byte).
pub fn ones_complement_sum16(b: &[u8]) -> u16 {
    let mut s: u32 = 0;
    for c in b.chunks(2) {
        s += u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)]) as u32;
    }
    while s > 0xFFFF {
        s = (s & 0xFFFF) + (s >> 16);
    }
    !(s as u16)
}

impl MbBeacon {
    pub const HEADER: usize = 14;

    pub fn parse(u: &[u8]) -> Result<Self> {
        need("MB beacon", u, Self::HEADER)?;
        let len = u[0x0C] as usize;
        need("MB beacon data", u, Self::HEADER + len)?;
        if u[4] > MB_BEACON_DATA_ATTR_VOLAT {
            return Err(Error::Invalid {
                what: "dataAttr",
                value: u[4] as u32,
            });
        }
        Ok(Self {
            head: [u[0], u[1], u[2], u[3]],
            data_attr: u[4],
            seq: [u[5], u[6]],
            beacon_no: u[7],
            sum: u16_at(u, 8),
            index: u[0x0A],
            count: u[0x0B],
            pad: u[0x0D],
            data: u[Self::HEADER..Self::HEADER + len].to_vec(),
            tail: u[Self::HEADER + len..].to_vec(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = self.head.to_vec();
        v.push(self.data_attr);
        v.extend_from_slice(&self.seq);
        v.push(self.beacon_no);
        put16(&mut v, self.sum);
        v.extend_from_slice(&[self.index, self.count, self.data.len() as u8, self.pad]);
        v.extend_from_slice(&self.data);
        v.extend_from_slice(&self.tail);
        v
    }

    /// The checksum recomputed over bytes 0x0A.. of the user area.
    pub fn computed_sum(&self) -> u16 {
        ones_complement_sum16(&self.to_bytes()[0x0A..])
    }

    pub fn sum_ok(&self) -> bool {
        self.computed_sum() == self.sum
    }
}

/// Concatenate the `FIXED_NORMAL` fragments `0..count` (any order, duplicates allowed if identical)
/// into the `MBGameInfoFixed` bytes. `None` when a fragment is missing or two disagree.
pub fn reassemble_fixed(frags: &[MbBeacon]) -> Option<Vec<u8>> {
    let fixed: Vec<&MbBeacon> = frags
        .iter()
        .filter(|f| f.data_attr == MB_BEACON_DATA_ATTR_FIXED_NORMAL)
        .collect();
    let count = fixed.first()?.count as usize;
    let mut parts: Vec<Option<&[u8]>> = alloc::vec![None; count];
    for f in fixed {
        let i = f.index as usize;
        if i >= count || f.count as usize != count {
            return None;
        }
        match parts[i] {
            Some(p) if p != f.data.as_slice() => return None,
            _ => parts[i] = Some(&f.data),
        }
    }
    let mut out = Vec::new();
    for p in parts {
        out.extend_from_slice(p?);
    }
    Some(out)
}
