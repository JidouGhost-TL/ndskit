//! Golden-corpus tests over real wireless records captured from retail hosts (see `CONVENTIONS.md`,
//! "Corpus tests").
//!
//! - `wm-parent-param`: one 64-byte `WMParentParam` per sample, as a host passed it to
//!   `WM_SetParentParameter`.
//! - `wm-request`: one WM request buffer per sample, as the ARM9 handed it to the ARM7.
//! - `wm-gameinfo`: one beacon user area per sample (the data a host set as its user game info).
//! - `dist-date-window`: one 8-byte distribution date-window record per sample.
//! - `wm-beacon-vendor`: one Nintendo vendor-element body per sample, from a host's over-the-air beacon.
//! - `mb-beacon`: one 112-byte Download Play beacon user area (one fragment) per sample.
//! - `mb-gameinfo-fixed`: one reassembled 856-byte `MBGameInfoFixed` per sample.
//!
//! Each digest holds the parsed fields, the byte-identical rewrite and coverage atoms. Skips unless
//! `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{hash_bytes, Args, Digest};
use nds_wireless::*;
use serde_json::{json, Value as Json};

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

fn cov(c: BTreeSet<String>) -> Json {
    json!(c.into_iter().collect::<Vec<_>>())
}

struct ParentParamSubject;

impl Digest for ParentParamSubject {
    fn digest(&self, b: &[u8], _: &Args) -> formatkit_core::Result<Json> {
        if b.len() != ParentParam::SIZE {
            return Err(malformed(
                "WMParentParam",
                format!("{} bytes, not 64", b.len()),
            ));
        }
        let p = ParentParam::parse(b).map_err(|e| malformed("parse", e))?;
        let mut c = BTreeSet::new();
        c.insert(format!("multiboot:{}", p.multi_boot_flag));
        c.insert(format!("entry:{}", p.entry_flag));
        c.insert(format!("cs:{}", p.cs_flag));
        c.insert(format!("ks:{}", p.ks_flag));
        c.insert(if p.user_game_info_length == 0 {
            "user-info:none".into()
        } else {
            "user-info:some".into()
        });
        c.insert(if wxc_is_common_ggid(p.ggid) {
            "ggid:wxc-common".into()
        } else {
            "ggid:title".into()
        });
        c.insert(match p.check() {
            Ok(()) => "check:ok".into(),
            Err(_) => "check:out-of-range".into(),
        });
        let rt = p.to_bytes() == b;
        if !rt {
            c.insert("roundtrip:differs".into());
        }
        Ok(json!({
            "ggid": format!("{:#010x}", p.ggid), "tgid": p.tgid, "user_game_info_length": p.user_game_info_length,
            "entry_flag": p.entry_flag, "max_entry": p.max_entry, "multi_boot_flag": p.multi_boot_flag,
            "ks_flag": p.ks_flag, "cs_flag": p.cs_flag, "beacon_period": p.beacon_period, "channel": p.channel,
            "parent_max_size": p.parent_max_size, "child_max_size": p.child_max_size,
            "attribute": p.attribute(), "rsv_nonzero": p.rsv1.iter().chain(&p.rsv2).chain(&p.rsv).any(|&x| x != 0),
            "roundtrip_ok": rt, "coverage": cov(c),
        }))
    }
}

struct RequestSubject;

impl Digest for RequestSubject {
    fn digest(&self, b: &[u8], _: &Args) -> formatkit_core::Result<Json> {
        let r = Request::parse(b).map_err(|e| malformed("parse", e))?;
        let mut c = BTreeSet::new();
        c.insert(format!("api:{}", r.name().to_ascii_lowercase()));
        let rt = r.to_bytes() == b;
        if !rt {
            c.insert("roundtrip:differs".into());
        }
        let halves: Vec<u16> = (0..6).filter_map(|i| r.half(i)).collect();
        Ok(
            json!({"apiid": r.apiid, "api": r.name(), "first_halves": halves, "len": b.len(),
                  "body_sha256": hash_bytes(&r.body), "roundtrip_ok": rt, "coverage": cov(c)}),
        )
    }
}

struct GameInfoUserSubject;

impl Digest for GameInfoUserSubject {
    fn digest(&self, b: &[u8], _: &Args) -> formatkit_core::Result<Json> {
        if b.is_empty() || b.len() > WM_SIZE_USER_GAMEINFO {
            return Err(malformed("user game info", format!("{} bytes", b.len())));
        }
        // wrap the user area in a game-info element and read it back: the element's own layout
        let p = ParentParam::parse(&[0u8; 64]).map_err(|e| malformed("pp", e))?;
        let gi = GameInfo::from_parent(&p, b);
        let bytes = gi.to_bytes();
        let back = GameInfo::parse(&bytes).map_err(|e| malformed("parse", e))?;
        let mut c = BTreeSet::new();
        c.insert(format!(
            "user-len:{}",
            if b.len().is_multiple_of(2) { "even" } else { "odd" }
        ));
        let rt = back.user == b && back.to_bytes() == bytes;
        if !rt {
            c.insert("roundtrip:differs".into());
        }
        Ok(
            json!({"len": b.len(), "sha256": hash_bytes(b), "element_len": bytes.len(), "valid": back.is_valid(),
                  "roundtrip_ok": rt, "coverage": cov(c)}),
        )
    }
}

struct DateWindowSubject;

impl Digest for DateWindowSubject {
    fn digest(&self, b: &[u8], _: &Args) -> formatkit_core::Result<Json> {
        if b.len() != DateWindow::SIZE {
            return Err(malformed("date window", format!("{} bytes", b.len())));
        }
        let w = DateWindow::parse(b).map_err(|e| malformed("parse", e))?;
        let f = |d: DistDate| format!("{:02}-{:02}-{:02}", d.year, d.month, d.day);
        let mut c = BTreeSet::new();
        c.insert(if w.start.year == w.end.year {
            "span:same-year".into()
        } else {
            "span:cross-year".into()
        });
        let rt = w.to_bytes() == b;
        if !rt {
            c.insert("roundtrip:differs".into());
        }
        let before = DistDate {
            day: w.start.day.wrapping_sub(1),
            ..w.start
        };
        Ok(
            json!({"start": f(w.start), "end": f(w.end), "open_at_start": w.is_open(w.start),
                  "open_at_end": w.is_open(w.end), "open_day_before_start": w.start.day > 1 && w.is_open(before),
                  "roundtrip_ok": rt, "coverage": cov(c)}),
        )
    }
}

struct VendorSubject;

impl Digest for VendorSubject {
    fn digest(&self, b: &[u8], _: &Args) -> formatkit_core::Result<Json> {
        let v = VendorElement::parse(b).map_err(|e| malformed("parse", e))?;
        let g = &v.game_info;
        let mut c = BTreeSet::new();
        c.insert(format!("attr:{:#04x}", g.attribute));
        c.insert(format!("gameinfo-ver:{}", g.ver));
        c.insert(format!("byte3:{}", g.platform));
        c.insert(if g.user.is_empty() {
            "user:none".into()
        } else {
            "user:some".into()
        });
        if b.len() != VendorElement::PREFIX + 16 + g.user.len() {
            c.insert("trailing-bytes".into());
        }
        let rt = v.to_bytes() == b[..VendorElement::PREFIX + 16 + g.user.len()];
        if !rt {
            c.insert("roundtrip:differs".into());
        }
        Ok(
            json!({"oui_type": v.oui_type, "a": v.a, "b": v.b, "magic": g.magic, "ver": g.ver, "byte3": g.platform,
                  "ggid": format!("{:#010x}", g.ggid), "tgid": g.tgid, "attribute": g.attribute,
                  "parent_max_size": g.parent_max_size, "child_max_size": g.child_max_size,
                  "user_len": g.user.len(), "user_sha256": hash_bytes(&g.user), "roundtrip_ok": rt,
                  "coverage": cov(c)}),
        )
    }
}

struct MbBeaconSubject;

impl Digest for MbBeaconSubject {
    fn digest(&self, b: &[u8], _: &Args) -> formatkit_core::Result<Json> {
        if b.len() != WM_SIZE_USER_GAMEINFO {
            return Err(malformed(
                "MB beacon",
                format!("{} bytes, not 112", b.len()),
            ));
        }
        let m = MbBeacon::parse(b).map_err(|e| malformed("parse", e))?;
        let mut c = BTreeSet::new();
        c.insert(format!("attr:{}", m.data_attr));
        c.insert(if m.sum_ok() {
            "sum:ok".into()
        } else {
            "sum:mismatch".into()
        });
        c.insert(if m.data.len() == 98 {
            "data:full".into()
        } else {
            "data:partial".into()
        });
        if m.head != [0; 4] || m.seq != [0; 2] {
            c.insert("head-or-seq:nonzero".into());
        }
        let rt = m.to_bytes() == b;
        if !rt {
            c.insert("roundtrip:differs".into());
        }
        Ok(
            json!({"data_attr": m.data_attr, "beacon_no": m.beacon_no, "index": m.index, "count": m.count,
                  "len": m.data.len(), "sum": m.sum, "sum_ok": m.sum_ok(), "data_sha256": hash_bytes(&m.data),
                  "roundtrip_ok": rt, "coverage": cov(c)}),
        )
    }
}

struct FixedSubject;

impl Digest for FixedSubject {
    fn digest(&self, b: &[u8], _: &Args) -> formatkit_core::Result<Json> {
        if b.len() != GameInfoFixed::SIZE {
            return Err(malformed(
                "MBGameInfoFixed",
                format!("{} bytes, not 856", b.len()),
            ));
        }
        let g = GameInfoFixed::parse(b).map_err(|e| malformed("parse", e))?;
        let name_len = g
            .game_name
            .iter()
            .position(|&x| x == 0)
            .unwrap_or(g.game_name.len());
        let intro_len = g
            .game_intro
            .iter()
            .position(|&x| x == 0)
            .unwrap_or(g.game_intro.len());
        let name = String::from_utf16_lossy(&g.game_name[..name_len]);
        let mut c = BTreeSet::new();
        c.insert(format!("max-players:{}", g.max_player_num));
        c.insert(if g.parent.name_length == 0 {
            "parent-name:empty".into()
        } else {
            "parent-name:set".into()
        });
        let rt = g.to_bytes() == b;
        if !rt {
            c.insert("roundtrip:differs".into());
        }
        Ok(
            json!({"palette0": g.palette[0], "icon_sha256": hash_bytes(&g.icon), "parent_player_no": g.parent.player_no,
                  "parent_name_length": g.parent.name_length, "max_player_num": g.max_player_num,
                  "game_name_sha256": hash_bytes(name.as_bytes()), "game_name_units": name_len,
                  "game_intro_units": intro_len, "roundtrip_ok": rt, "coverage": cov(c)}),
        )
    }
}

#[test]
fn wm_beacon_vendor_matches_spec() {
    formatkit_corpus_test::run_dir("wm-beacon-vendor", &VendorSubject);
}

#[test]
fn mb_beacon_matches_spec() {
    formatkit_corpus_test::run_dir("mb-beacon", &MbBeaconSubject);
}

#[test]
fn mb_gameinfo_fixed_matches_spec() {
    formatkit_corpus_test::run_dir("mb-gameinfo-fixed", &FixedSubject);
}

#[test]
fn wm_parent_param_matches_spec() {
    formatkit_corpus_test::run_dir("wm-parent-param", &ParentParamSubject);
}

#[test]
fn wm_request_matches_spec() {
    formatkit_corpus_test::run_dir("wm-request", &RequestSubject);
}

#[test]
fn wm_gameinfo_matches_spec() {
    formatkit_corpus_test::run_dir("wm-gameinfo", &GameInfoUserSubject);
}

#[test]
fn dist_date_window_matches_spec() {
    formatkit_corpus_test::run_dir("dist-date-window", &DateWindowSubject);
}
