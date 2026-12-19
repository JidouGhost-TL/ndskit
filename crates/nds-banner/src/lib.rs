//! Nintendo DS cartridge banner: the icon and localized titles a launcher shows.
//!
//! The banner file sits at the ROM offset in cartridge header field 0x068
//! ([`nds_rom::Header::banner_offset`]). Layout, from the official sources:
//!
//! | Offset | Size | Field | Present from |
//! |---|---|---|---|
//! | 0x000 | 1 | `version` (1, 2 or 3) | v1 |
//! | 0x001 | 1 | `platform` (`reserved_A` in v1; 1 = TWL animated banner) | v1 |
//! | 0x002 | 2 | `crc16_v1` over 0x020..0x840 | v1 |
//! | 0x004 | 2 | `crc16_v2` over 0x020..0x940 | v2 |
//! | 0x006 | 2 | `crc16_v3` over 0x020..0xA40 | v3 |
//! | 0x008 | 2 | `crc16_anime` over 0x1240..0x23C0 | TWL |
//! | 0x00A | 22 | reserved | |
//! | 0x020 | 512 | icon image: 32×32, 4 bpp, 4×4 characters of 8×8, 1D mapping | v1 |
//! | 0x220 | 32 | icon palette: 16 × BGR555 (color 0 transparent) | v1 |
//! | 0x240 | 6 × 256 | titles JP, EN, FR, DE, IT, ES: 128 × UTF-16LE, no BOM | v1 |
//! | 0x840 | 256 | title CN (version 2) | v2 |
//! | 0x940 | 256 | title KO (version 3) | v3 |
//! | 0xA40 | 0x800 | reserved | TWL |
//! | 0x1240 | 0x1000 | animation images: 8 × 512 (same format as the icon) | TWL |
//! | 0x2240 | 0x100 | animation palettes: 8 × 16 BGR555 | TWL |
//! | 0x2340 | 0x80 | animation control: 64 × `{ frameCount:u8, frameInfo:u8 }` | TWL |
//!
//! Sources (official Nintendo material only):
//! * NitroSDK technical note *NitroROM File System Specifications*
//!   (`docs/TechnicalNotes/NitroRomFormat.pdf`) §1(g): `BannerHeader`
//!   (`version`, `reserved_A`, `crc16_v1`, `reserved_B[28]`) and `BannerFileV1`
//!   (`image[32*32/2]`, `pltt[16*2]`, `gameName[6][128]`), 2112 bytes; the file is
//!   512-byte aligned in the ROM.
//! * NitroSDK `man/tools/makebanner.html` and technical note
//!   *AboutExtendedLanguage.pdf* §3.2.3/§4.2.2: banner version 2 adds the Chinese title,
//!   version 3 the Korean title; titles are stored JP/EN/FR/GE/IT/SP/CN/HN, UTF-16LE
//!   without BOM, at most 128 characters including line breaks.
//! * TwlSDK `include/twl/na/ARM9/sub_banner.h`: `NASubBannerHeader` (`version`,
//!   `platform`, `crc16_v1`, `crc16_v2`, `crc16_v3`, `crc16_anime`, `reserved_[22]`),
//!   `NASubBannerAnime` (`image[8][16]` of `GXCharFmt16`, `pltt[8][16]` of `GXRgb`,
//!   `control[64]`) and `NASubBannerControl` (`frameCount:8`; `cellNo:3`, `plttNo:3`,
//!   `flipH:1`, `flipV:1`, or `animeType` in the terminating record); TwlSDK
//!   `man/na/subBanner/NASubBanner.html` for the control semantics (frameCount 0
//!   terminates; then animeType 0 loops, 1 stops on the last frame) and
//!   `man/tools/about_Banner.html` (a TWL banner is the NTR banner plus animation data).
//! * The TWL banner's total size (0x23C0) and therefore the animation offset (0x1240)
//!   come from the SDK's own `include/twl/specfiles/default.bnr`; the CRC coverage of
//!   all four checksums was confirmed against that file and the NitroSDK
//!   `include/nitro/specfiles/default.bnr`. The checksum is CRC-16 with polynomial
//!   0xA001 (reflected) and seed 0xFFFF (`SVC_GetCRC16`), i.e. CRC-16/MODBUS.
//!
//! [`Banner::parse`] keeps every stored byte, so [`Banner::to_bytes`] is
//! byte-identical. CRC mismatches are reported by [`Banner::crc_status`] /
//! [`Banner::verify`], not by parse, so a damaged banner stays inspectable.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(all(test, not(feature = "std")))]
extern crate std;

/// `alloc` names the `std` prelude would otherwise provide.
#[allow(unused_imports)]
mod prelude {
    pub(crate) use alloc::borrow::ToOwned;
    pub(crate) use alloc::boxed::Box;
    pub(crate) use alloc::string::{String, ToString};
    pub(crate) use alloc::vec::Vec;
    pub(crate) use alloc::{format, vec};
}
#[allow(unused_imports)]
use prelude::*;

pub mod catalog;

use core::fmt;

use formatkit_core::checksum::Crc16Params;
use formatkit_core::Image;
use formatkit_pixel::{unpack_4bpp_into, Alpha555Policy, NibbleOrder, Pixel16Format};

/// Size of the banner header.
pub const HEADER_LEN: usize = 0x20;
/// Icon image bytes (32×32 at 4 bpp).
pub const IMAGE_LEN: usize = 32 * 32 / 2;
/// Palette entries.
pub const PALETTE_LEN: usize = 16;
/// UTF-16 code units per title.
pub const TITLE_CHARS: usize = 128;
/// Bytes per title.
pub const TITLE_LEN: usize = TITLE_CHARS * 2;
/// Icon side in pixels.
pub const ICON_SIZE: usize = 32;
/// Offset of the icon image.
pub const IMAGE_OFFSET: usize = HEADER_LEN;
/// Offset of the icon palette.
pub const PALETTE_OFFSET: usize = IMAGE_OFFSET + IMAGE_LEN;
/// Offset of the first title.
pub const TITLES_OFFSET: usize = PALETTE_OFFSET + PALETTE_LEN * 2;
/// Size of a version-1 banner (6 titles).
pub const V1_LEN: usize = TITLES_OFFSET + 6 * TITLE_LEN;
/// Size of a version-2 banner (7 titles).
pub const V2_LEN: usize = V1_LEN + TITLE_LEN;
/// Size of a version-3 banner (8 titles).
pub const V3_LEN: usize = V2_LEN + TITLE_LEN;
/// Offset of the TWL animation data.
pub const ANIME_OFFSET: usize = 0x1240;
/// Animation frames (images and palettes).
pub const ANIME_PATTERNS: usize = 8;
/// Animation control records.
pub const ANIME_CONTROLS: usize = 64;
/// Size of the TWL animation data.
pub const ANIME_LEN: usize =
    ANIME_PATTERNS * IMAGE_LEN + ANIME_PATTERNS * PALETTE_LEN * 2 + ANIME_CONTROLS * 2;
/// Size of a TWL (animated) banner.
pub const TWL_LEN: usize = ANIME_OFFSET + ANIME_LEN;
/// `platform` value of a TWL banner.
pub const PLATFORM_TWL: u8 = 1;

/// Title languages in stored order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    Japanese,
    English,
    French,
    German,
    Italian,
    Spanish,
    /// Present from banner version 2.
    Chinese,
    /// Present from banner version 3.
    Korean,
}

impl Language {
    pub const ALL: [Language; 8] = [
        Self::Japanese,
        Self::English,
        Self::French,
        Self::German,
        Self::Italian,
        Self::Spanish,
        Self::Chinese,
        Self::Korean,
    ];

    /// The banner spec file key (`JP`, `EN`, `FR`, `GE`, `IT`, `SP`, `CN`, `HN`).
    pub fn bsf_key(self) -> &'static str {
        ["JP", "EN", "FR", "GE", "IT", "SP", "CN", "HN"][self as usize]
    }

    /// ISO 639-1 code.
    pub fn code(self) -> &'static str {
        ["ja", "en", "fr", "de", "it", "es", "zh", "ko"][self as usize]
    }
}

/// The banner kinds the documents define.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Version 1: six titles.
    V1,
    /// Version 2: adds the Chinese title.
    V2,
    /// Version 3: adds the Korean title.
    V3,
    /// Version 3 with platform 1: the TWL banner with icon animation.
    Twl,
}

impl Kind {
    /// Stored size of this kind.
    pub fn size(self) -> usize {
        match self {
            Self::V1 => V1_LEN,
            Self::V2 => V2_LEN,
            Self::V3 => V3_LEN,
            Self::Twl => TWL_LEN,
        }
    }

    /// Number of titles.
    pub fn titles(self) -> usize {
        match self {
            Self::V1 => 6,
            Self::V2 => 7,
            Self::V3 | Self::Twl => 8,
        }
    }

    /// The `(version, platform)` header bytes.
    pub fn header_bytes(self) -> (u8, u8) {
        match self {
            Self::V1 => (1, 0),
            Self::V2 => (2, 0),
            Self::V3 => (3, 0),
            Self::Twl => (3, PLATFORM_TWL),
        }
    }

    /// Classify header bytes, or `None` for an undocumented combination.
    pub fn from_header(version: u8, platform: u8) -> Option<Self> {
        Some(match (version, platform) {
            (1, 0) => Self::V1,
            (2, 0) => Self::V2,
            (3, 0) => Self::V3,
            (3, PLATFORM_TWL) => Self::Twl,
            _ => return None,
        })
    }

    /// Stored size implied by the first two bytes of a banner, if documented.
    pub fn sniff(data: &[u8]) -> Option<Self> {
        Self::from_header(*data.first()?, *data.get(1)?)
    }

    /// The kind whose bytes are actually stored at the start of `data`.
    ///
    /// The header's version names the kind, and its checksums say how far the stored
    /// banner reaches: an image may carry a later version number over a shorter banner
    /// (the later checksums then do not verify and the next region starts inside the
    /// span the version implies). When the checksum of the named kind does not verify
    /// but one of an earlier version does, the stored banner is that earlier, shorter
    /// kind; otherwise it is the named kind.
    pub fn stored(data: &[u8]) -> Option<Self> {
        let named = Self::sniff(data)?;
        let verifies = |slot: CrcSlot| {
            let r = slot.range();
            let at = slot.offset();
            data.len() >= r.end
                && crc16(&data[r]) == u16::from_le_bytes([data[at], data[at + 1]])
        };
        let own = match named {
            Self::V1 => return Some(named),
            Self::V2 => CrcSlot::V2,
            Self::V3 | Self::Twl => CrcSlot::V3,
        };
        if verifies(own) {
            return Some(named);
        }
        let shorter: &[(CrcSlot, Kind)] = match named {
            Self::V2 => &[(CrcSlot::V1, Self::V1)],
            _ => &[(CrcSlot::V2, Self::V2), (CrcSlot::V1, Self::V1)],
        };
        Some(
            shorter
                .iter()
                .find(|(slot, _)| verifies(*slot))
                .map_or(named, |(_, kind)| *kind),
        )
    }
}

/// Which checksum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrcSlot {
    V1,
    V2,
    V3,
    Anime,
}

impl CrcSlot {
    pub const ALL: [CrcSlot; 4] = [Self::V1, Self::V2, Self::V3, Self::Anime];

    /// The byte range the checksum covers.
    pub fn range(self) -> core::ops::Range<usize> {
        match self {
            Self::V1 => HEADER_LEN..V1_LEN,
            Self::V2 => HEADER_LEN..V2_LEN,
            Self::V3 => HEADER_LEN..V3_LEN,
            Self::Anime => ANIME_OFFSET..TWL_LEN,
        }
    }

    /// Offset of the stored value in the header.
    pub fn offset(self) -> usize {
        2 + 2 * self as usize
    }

    /// The checksums a banner kind carries.
    pub fn for_kind(kind: Kind) -> &'static [CrcSlot] {
        match kind {
            Kind::V1 => &Self::ALL[..1],
            Kind::V2 => &Self::ALL[..2],
            Kind::V3 => &Self::ALL[..3],
            Kind::Twl => &Self::ALL,
        }
    }

    pub fn name(self) -> &'static str {
        ["crc16_v1", "crc16_v2", "crc16_v3", "crc16_anime"][self as usize]
    }
}

/// Banner parse or verification failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BannerError {
    /// Fewer bytes than the banner kind needs.
    Truncated { need: usize, have: usize },
    /// `(version, platform)` is not a documented banner kind.
    UnknownVersion { version: u8, platform: u8 },
    /// A checksum does not match its range.
    BadCrc {
        slot: CrcSlot,
        stored: u16,
        computed: u16,
    },
    /// A model value cannot be stored.
    Invalid(String),
}

impl fmt::Display for BannerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { need, have } => {
                write!(f, "banner truncated: need {need} bytes, have {have}")
            }
            Self::UnknownVersion { version, platform } => write!(
                f,
                "undocumented banner version {version} / platform {platform}"
            ),
            Self::BadCrc {
                slot,
                stored,
                computed,
            } => write!(
                f,
                "{} is {stored:#06x}, computed {computed:#06x}",
                slot.name()
            ),
            Self::Invalid(m) => write!(f, "invalid banner: {m}"),
        }
    }
}

impl core::error::Error for BannerError {}

/// One 32×32 16-color picture: character data and palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Icon {
    /// 4×4 characters of 8×8 pixels, 1D mapping, 4 bpp low nibble first.
    pub image: [u8; IMAGE_LEN],
    /// 16 BGR555 colors; index 0 is transparent.
    pub palette: [u16; PALETTE_LEN],
}

/// Unpack 32×32 character data into row-major palette indices.
pub fn image_indices(image: &[u8; IMAGE_LEN]) -> [u8; ICON_SIZE * ICON_SIZE] {
    let mut out = [0u8; ICON_SIZE * ICON_SIZE];
    let mut tile = [0u8; 64];
    for (t, chunk) in image.chunks_exact(32).enumerate() {
        // Infallible: 32 bytes hold exactly 64 indices.
        let _ = unpack_4bpp_into(chunk, NibbleOrder::LowFirst, &mut tile);
        let (tx, ty) = (t % 4, t / 4);
        for row in 0..8 {
            let dst = (ty * 8 + row) * ICON_SIZE + tx * 8;
            out[dst..dst + 8].copy_from_slice(&tile[row * 8..row * 8 + 8]);
        }
    }
    out
}

/// Pack row-major palette indices (`0..=15`, higher bits ignored) into character data.
pub fn pack_image(indices: &[u8; ICON_SIZE * ICON_SIZE]) -> [u8; IMAGE_LEN] {
    let mut out = [0u8; IMAGE_LEN];
    for t in 0..16 {
        let (tx, ty) = (t % 4, t / 4);
        for row in 0..8 {
            for col in (0..8).step_by(2) {
                let src = (ty * 8 + row) * ICON_SIZE + tx * 8 + col;
                out[t * 32 + row * 4 + col / 2] = (indices[src] & 0x0F) | (indices[src + 1] << 4);
            }
        }
    }
    out
}

/// Render 32×32 character data with a palette to RGBA (index 0 transparent).
pub fn render(
    image: &[u8; IMAGE_LEN],
    palette: &[u16; PALETTE_LEN],
    flip_h: bool,
    flip_v: bool,
) -> Image {
    let idx = image_indices(image);
    let mut rgba = vec![0u8; ICON_SIZE * ICON_SIZE * 4];
    for y in 0..ICON_SIZE {
        for x in 0..ICON_SIZE {
            let sx = if flip_h { ICON_SIZE - 1 - x } else { x };
            let sy = if flip_v { ICON_SIZE - 1 - y } else { y };
            let i = idx[sy * ICON_SIZE + sx] as usize;
            let px = if i == 0 {
                [0, 0, 0, 0]
            } else {
                Pixel16Format::Bgr555(Alpha555Policy::Opaque).decode(palette[i])
            };
            let o = (y * ICON_SIZE + x) * 4;
            rgba[o..o + 4].copy_from_slice(&px);
        }
    }
    Image {
        width: ICON_SIZE as u32,
        height: ICON_SIZE as u32,
        rgba,
    }
}

impl Icon {
    /// Row-major palette indices.
    pub fn indices(&self) -> [u8; ICON_SIZE * ICON_SIZE] {
        image_indices(&self.image)
    }

    /// Build from row-major indices and a palette.
    pub fn from_indices(
        indices: &[u8; ICON_SIZE * ICON_SIZE],
        palette: [u16; PALETTE_LEN],
    ) -> Self {
        Self {
            image: pack_image(indices),
            palette,
        }
    }

    /// RGBA rendering (index 0 transparent).
    pub fn to_image(&self) -> Image {
        render(&self.image, &self.palette, false, false)
    }
}

/// One animation control record (`NASubBannerControl`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Control {
    /// Frames this key is shown; 0 terminates the sequence.
    pub frame_count: u8,
    /// `frameInfo` bit-field byte, or `animeType` in the terminating record.
    pub info: u8,
}

impl Control {
    /// `cellNo`: which animation image.
    pub fn cell(self) -> u8 {
        self.info & 7
    }
    /// `plttNo`: which animation palette.
    pub fn palette(self) -> u8 {
        (self.info >> 3) & 7
    }
    pub fn flip_h(self) -> bool {
        self.info & 0x40 != 0
    }
    pub fn flip_v(self) -> bool {
        self.info & 0x80 != 0
    }
    pub fn is_end(self) -> bool {
        self.frame_count == 0
    }
    pub fn new(frame_count: u8, cell: u8, palette: u8, flip_h: bool, flip_v: bool) -> Self {
        Self {
            frame_count,
            info: (cell & 7) | ((palette & 7) << 3) | ((flip_h as u8) << 6) | ((flip_v as u8) << 7),
        }
    }
}

/// What happens after the last key frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndMode {
    /// `animeType` 0.
    Loop,
    /// `animeType` 1.
    Stop,
    /// Any other `animeType` value.
    Other(u8),
}

/// The TWL icon animation (`NASubBannerAnime`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Animation {
    pub images: [[u8; IMAGE_LEN]; ANIME_PATTERNS],
    pub palettes: [[u16; PALETTE_LEN]; ANIME_PATTERNS],
    pub controls: [Control; ANIME_CONTROLS],
}

impl Animation {
    /// The key frames before the terminator.
    pub fn keys(&self) -> &[Control] {
        let end = self
            .controls
            .iter()
            .position(|c| c.is_end())
            .unwrap_or(ANIME_CONTROLS);
        &self.controls[..end]
    }

    /// The end behaviour, if the sequence is terminated.
    pub fn end_mode(&self) -> Option<EndMode> {
        let term = self.controls.iter().find(|c| c.is_end())?;
        Some(match term.info {
            0 => EndMode::Loop,
            1 => EndMode::Stop,
            v => EndMode::Other(v),
        })
    }

    /// RGBA rendering of one key frame.
    pub fn render_key(&self, key: Control) -> Image {
        render(
            &self.images[key.cell() as usize],
            &self.palettes[key.palette() as usize],
            key.flip_h(),
            key.flip_v(),
        )
    }
}

/// A parsed banner. Every stored byte is retained.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    pub kind: Kind,
    /// The four stored checksum words, in header order (unused slots are reserved
    /// bytes in older versions and kept as stored).
    pub crc16: [u16; 4],
    /// Header bytes 0x0A..0x20.
    pub reserved: [u8; 22],
    pub icon: Icon,
    /// Titles as stored (UTF-16 code units, NUL padded), `kind.titles()` of them.
    pub titles: Vec<[u16; TITLE_CHARS]>,
    /// TWL: bytes 0xA40..0x1240.
    pub twl_reserved: Vec<u8>,
    /// TWL: the icon animation.
    pub animation: Option<Animation>,
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn read_palette(b: &[u8]) -> [u16; PALETTE_LEN] {
    let mut p = [0u16; PALETTE_LEN];
    for (i, c) in p.iter_mut().enumerate() {
        *c = u16_at(b, i * 2);
    }
    p
}

/// Decode a stored title: up to the first NUL, unpaired surrogates as U+FFFD.
pub fn decode_title(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// Encode a title, NUL padded; errors past 128 code units.
pub fn encode_title(text: &str) -> Result<[u16; TITLE_CHARS], BannerError> {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() > TITLE_CHARS {
        return Err(BannerError::Invalid(format!(
            "title is {} UTF-16 units, at most {TITLE_CHARS}",
            units.len()
        )));
    }
    let mut out = [0u16; TITLE_CHARS];
    out[..units.len()].copy_from_slice(&units);
    Ok(out)
}

/// CRC-16 (`SVC_GetCRC16`, seed 0xFFFF) of `data`.
pub fn crc16(data: &[u8]) -> u16 {
    Crc16Params::MODBUS.compute(data)
}

/// State of one checksum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrcCheck {
    pub slot: CrcSlot,
    pub stored: u16,
    pub computed: u16,
}

impl CrcCheck {
    pub fn ok(&self) -> bool {
        self.stored == self.computed
    }
}

impl Banner {
    /// Parse the banner at the start of `data` (bytes past its size are ignored).
    pub fn parse(data: &[u8]) -> Result<Self, BannerError> {
        if data.len() < HEADER_LEN {
            return Err(BannerError::Truncated {
                need: HEADER_LEN,
                have: data.len(),
            });
        }
        let kind = Kind::from_header(data[0], data[1]).ok_or(BannerError::UnknownVersion {
            version: data[0],
            platform: data[1],
        })?;
        let need = kind.size();
        if data.len() < need {
            return Err(BannerError::Truncated {
                need,
                have: data.len(),
            });
        }
        let b = &data[..need];
        let mut crc16 = [0u16; 4];
        for (i, c) in crc16.iter_mut().enumerate() {
            *c = u16_at(b, 2 + i * 2);
        }
        let mut reserved = [0u8; 22];
        reserved.copy_from_slice(&b[0x0A..HEADER_LEN]);
        let mut image = [0u8; IMAGE_LEN];
        image.copy_from_slice(&b[IMAGE_OFFSET..PALETTE_OFFSET]);
        let icon = Icon {
            image,
            palette: read_palette(&b[PALETTE_OFFSET..TITLES_OFFSET]),
        };
        let titles = (0..kind.titles())
            .map(|t| {
                let base = TITLES_OFFSET + t * TITLE_LEN;
                let mut units = [0u16; TITLE_CHARS];
                for (i, u) in units.iter_mut().enumerate() {
                    *u = u16_at(b, base + i * 2);
                }
                units
            })
            .collect();
        let (twl_reserved, animation) = if kind == Kind::Twl {
            let a = &b[ANIME_OFFSET..];
            let mut images = [[0u8; IMAGE_LEN]; ANIME_PATTERNS];
            for (i, img) in images.iter_mut().enumerate() {
                img.copy_from_slice(&a[i * IMAGE_LEN..(i + 1) * IMAGE_LEN]);
            }
            let pal_base = ANIME_PATTERNS * IMAGE_LEN;
            let mut palettes = [[0u16; PALETTE_LEN]; ANIME_PATTERNS];
            for (i, p) in palettes.iter_mut().enumerate() {
                *p = read_palette(&a[pal_base + i * PALETTE_LEN * 2..]);
            }
            let ctl_base = pal_base + ANIME_PATTERNS * PALETTE_LEN * 2;
            let mut controls = [Control::default(); ANIME_CONTROLS];
            for (i, c) in controls.iter_mut().enumerate() {
                *c = Control {
                    frame_count: a[ctl_base + i * 2],
                    info: a[ctl_base + i * 2 + 1],
                };
            }
            (
                b[V3_LEN..ANIME_OFFSET].to_vec(),
                Some(Animation {
                    images,
                    palettes,
                    controls,
                }),
            )
        } else {
            (Vec::new(), None)
        };
        Ok(Self {
            kind,
            crc16,
            reserved,
            icon,
            titles,
            twl_reserved,
            animation,
        })
    }

    /// Parse the banner a cartridge image's header points at.
    pub fn from_rom(image: &[u8]) -> Result<Option<Self>, BannerError> {
        let header = nds_rom::Header::parse(image)
            .map_err(|e| BannerError::Invalid(format!("cartridge header: {e}")))?;
        if header.banner_offset == 0 {
            return Ok(None);
        }
        let data = image
            .get(header.banner_offset as usize..)
            .ok_or(BannerError::Truncated {
                need: header.banner_offset as usize + HEADER_LEN,
                have: image.len(),
            })?;
        Self::parse(data).map(Some)
    }

    /// A new banner with the given titles (missing ones empty) and correct checksums.
    pub fn new(kind: Kind, icon: Icon, titles: &[&str]) -> Result<Self, BannerError> {
        if titles.len() > kind.titles() {
            return Err(BannerError::Invalid(format!(
                "{} titles, this version holds {}",
                titles.len(),
                kind.titles()
            )));
        }
        let mut stored = vec![[0u16; TITLE_CHARS]; kind.titles()];
        for (slot, text) in stored.iter_mut().zip(titles) {
            *slot = encode_title(text)?;
        }
        let animation = (kind == Kind::Twl).then(|| Animation {
            images: [icon.image; ANIME_PATTERNS],
            palettes: [icon.palette; ANIME_PATTERNS],
            controls: {
                let mut c = [Control::default(); ANIME_CONTROLS];
                c[0] = Control::new(1, 0, 0, false, false);
                c
            },
        });
        let mut banner = Self {
            kind,
            crc16: [0; 4],
            reserved: [0; 22],
            icon,
            titles: stored,
            twl_reserved: if kind == Kind::Twl {
                vec![0; ANIME_OFFSET - V3_LEN]
            } else {
                Vec::new()
            },
            animation,
        };
        banner.update_crcs()?;
        Ok(banner)
    }

    /// Serialize; byte-identical to the parsed input.
    pub fn to_bytes(&self) -> Result<Vec<u8>, BannerError> {
        let kind = self.kind;
        if self.titles.len() != kind.titles() {
            return Err(BannerError::Invalid(format!(
                "{} titles stored, {:?} has {}",
                self.titles.len(),
                kind,
                kind.titles()
            )));
        }
        let mut out = Vec::with_capacity(kind.size());
        let (version, platform) = kind.header_bytes();
        out.push(version);
        out.push(platform);
        for c in self.crc16 {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out.extend_from_slice(&self.reserved);
        out.extend_from_slice(&self.icon.image);
        for c in self.icon.palette {
            out.extend_from_slice(&c.to_le_bytes());
        }
        for t in &self.titles {
            for u in t {
                out.extend_from_slice(&u.to_le_bytes());
            }
        }
        if kind == Kind::Twl {
            let anim = self
                .animation
                .as_ref()
                .ok_or_else(|| BannerError::Invalid("TWL banner without animation".into()))?;
            if self.twl_reserved.len() != ANIME_OFFSET - V3_LEN {
                return Err(BannerError::Invalid(format!(
                    "TWL reserved area is {} bytes, must be {}",
                    self.twl_reserved.len(),
                    ANIME_OFFSET - V3_LEN
                )));
            }
            out.extend_from_slice(&self.twl_reserved);
            for img in &anim.images {
                out.extend_from_slice(img);
            }
            for p in &anim.palettes {
                for c in p {
                    out.extend_from_slice(&c.to_le_bytes());
                }
            }
            for c in &anim.controls {
                out.push(c.frame_count);
                out.push(c.info);
            }
        } else if self.animation.is_some() || !self.twl_reserved.is_empty() {
            return Err(BannerError::Invalid(format!(
                "{kind:?} banner cannot carry animation data"
            )));
        }
        debug_assert_eq!(out.len(), kind.size());
        Ok(out)
    }

    /// Every checksum this banner's kind carries, stored vs computed.
    pub fn crc_status(&self) -> Result<Vec<CrcCheck>, BannerError> {
        let bytes = self.to_bytes()?;
        Ok(CrcSlot::for_kind(self.kind)
            .iter()
            .map(|&slot| CrcCheck {
                slot,
                stored: self.crc16[slot as usize],
                computed: crc16(&bytes[slot.range()]),
            })
            .collect())
    }

    /// Fail on the first checksum that does not match.
    pub fn verify(&self) -> Result<(), BannerError> {
        for c in self.crc_status()? {
            if !c.ok() {
                return Err(BannerError::BadCrc {
                    slot: c.slot,
                    stored: c.stored,
                    computed: c.computed,
                });
            }
        }
        Ok(())
    }

    /// Recompute the checksums this banner's kind carries.
    pub fn update_crcs(&mut self) -> Result<(), BannerError> {
        for c in self.crc_status()? {
            self.crc16[c.slot as usize] = c.computed;
        }
        Ok(())
    }

    /// Decoded title for a language, if this version stores it.
    pub fn title(&self, lang: Language) -> Option<String> {
        self.titles.get(lang as usize).map(|t| decode_title(t))
    }

    /// Replace a title (checksums are not updated; call [`Banner::update_crcs`]).
    pub fn set_title(&mut self, lang: Language, text: &str) -> Result<(), BannerError> {
        let slot = self.titles.get_mut(lang as usize).ok_or_else(|| {
            BannerError::Invalid(format!("{:?} banners have no {lang:?} title", self.kind))
        })?;
        *slot = encode_title(text)?;
        Ok(())
    }

    /// The static icon as PNG.
    pub fn icon_png(&self) -> Result<Vec<u8>, BannerError> {
        png(&self.icon.to_image())
    }

    /// Neutral JSON: kind, checksums, titles per language, animation sequence.
    pub fn to_json(&self) -> serde_json::Value {
        let crcs = self.crc_status().unwrap_or_default();
        let titles: serde_json::Map<String, serde_json::Value> = Language::ALL
            .iter()
            .filter_map(|&l| {
                self.title(l)
                    .map(|t| (l.code().to_string(), serde_json::Value::String(t)))
            })
            .collect();
        let (version, platform) = self.kind.header_bytes();
        serde_json::json!({
            "format": "NDS banner",
            "version": version,
            "platform": platform,
            "kind": format!("{:?}", self.kind),
            "size": self.kind.size(),
            "crc16": crcs.iter().map(|c| serde_json::json!({
                "name": c.slot.name(),
                "stored": format!("{:#06x}", c.stored),
                "computed": format!("{:#06x}", c.computed),
                "ok": c.ok(),
            })).collect::<Vec<_>>(),
            "titles": titles,
            "icon": {
                "palette": self.icon.palette.iter().map(|c| format!("{c:#06x}")).collect::<Vec<_>>(),
            },
            "animation": self.animation.as_ref().map(|a| serde_json::json!({
                "end": match a.end_mode() {
                    Some(EndMode::Loop) => serde_json::json!("loop"),
                    Some(EndMode::Stop) => serde_json::json!("stop"),
                    Some(EndMode::Other(v)) => serde_json::json!(v),
                    None => serde_json::Value::Null,
                },
                "keys": a.keys().iter().map(|k| serde_json::json!({
                    "frames": k.frame_count,
                    "cell": k.cell(),
                    "palette": k.palette(),
                    "flip_h": k.flip_h(),
                    "flip_v": k.flip_v(),
                })).collect::<Vec<_>>(),
            })),
        })
    }

    /// Write `banner.json`, `icon.png`, and for TWL banners `anim_cellN_palP.png`
    /// for each image/palette pair the key frames use. Returns the files written.
    #[cfg(feature = "std")]
    pub fn export(&self, out_dir: &std::path::Path) -> std::io::Result<Vec<std::path::PathBuf>> {
        let io = |e: BannerError| std::io::Error::other(e.to_string());
        std::fs::create_dir_all(out_dir)?;
        let mut written = Vec::new();
        let mut put = |name: String, bytes: &[u8]| -> std::io::Result<()> {
            let p = out_dir.join(name);
            std::fs::write(&p, bytes)?;
            written.push(p);
            Ok(())
        };
        let json = serde_json::to_vec_pretty(&self.to_json()).map_err(std::io::Error::other)?;
        put("banner.json".into(), &json)?;
        put("icon.png".into(), &self.icon_png().map_err(io)?)?;
        if let Some(a) = &self.animation {
            let mut seen = Vec::new();
            for k in a.keys() {
                let key = (k.cell(), k.palette());
                if seen.contains(&key) {
                    continue;
                }
                seen.push(key);
                let img = render(
                    &a.images[key.0 as usize],
                    &a.palettes[key.1 as usize],
                    false,
                    false,
                );
                put(
                    format!("anim_cell{}_pal{}.png", key.0, key.1),
                    &png(&img).map_err(io)?,
                )?;
            }
        }
        Ok(written)
    }
}

fn png(img: &Image) -> Result<Vec<u8>, BannerError> {
    formatkit_image::encode_png_rgba(img, formatkit_image::PngEncodeOptions::STORED, 1 << 20)
        .map_err(|e| BannerError::Invalid(format!("PNG encode: {e}")))
}
