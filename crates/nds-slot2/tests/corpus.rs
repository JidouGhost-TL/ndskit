//! Golden-corpus tests over real slot-2 data (see `CONVENTIONS.md`, "Corpus tests").
//!
//! - `slot2-cartridge-header`: the first 0xC0 bytes of real cartridge images, as a DS program reads them
//!   through the slot-2 ROM space.
//! - `slot2-vib-pulse`: 60-byte `VIBPulseState` patterns found in shipped programs.
//!
//! Skips unless `FORMATKIT_CORPUS_DIR` is set; run through `tools/run-corpus-safe.sh`.

use std::collections::BTreeSet;

use formatkit_corpus_test::{with_file_hash, Args, Digest};
use nds_slot2::{CtrdgHeader, PulseRule, PulseState, HEADER_SIZE, PULSE_STATE_SIZE};
use serde_json::json;

fn malformed(what: &str, e: impl std::fmt::Display) -> formatkit_core::Error {
    formatkit_core::Error::Malformed(format!("{what}: {e}"))
}

struct Header;

impl Digest for Header {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let h = CtrdgHeader::parse(bytes).map_err(|e| malformed("parse", e))?;
        let mut cov = BTreeSet::new();
        let roundtrip_ok = h.to_bytes()[..] == bytes[..HEADER_SIZE];
        if !roundtrip_ok {
            cov.insert("roundtrip:differs".to_string());
        }
        cov.insert(format!(
            "rom-code:{}",
            if h.is_rom_cartridge() {
                "0x96"
            } else {
                "other"
            }
        ));
        let m = h.module_id;
        cov.insert(format!(
            "module-id:{}",
            if m.raw == 0 {
                "zero"
            } else if m.raw == 0xFFFF {
                "ffff"
            } else {
                "other"
            }
        ));
        cov.insert(format!(
            "ex-lsi-id:{}",
            if m.disable_ex_lsi_id() {
                "disabled"
            } else {
                "enabled"
            }
        ));
        if h.reserved_a.iter().any(|&x| x != 0) {
            cov.insert("reserved-a:nonzero".into());
        }
        if h.soft_version != 0 {
            cov.insert("soft-version:nonzero".into());
        }
        // Bits that read as "fitted" under the negative logic; what a module ID means on a ROM cartridge is
        // the program's decision (see the man pages), so this is the raw reading only.
        let clear: Vec<u8> = (0..8).filter(|i| m.has_bits(1 << i)).collect();
        cov.insert(format!(
            "bit-id:{}-clear",
            if clear.len() == 8 {
                "all"
            } else if clear.is_empty() {
                "none"
            } else {
                "some"
            }
        ));
        if bytes.len() > HEADER_SIZE {
            cov.insert("sample:longer-than-header".into());
        }
        let d = json!({
            "start_address": h.start_address,
            "title_name": String::from_utf8_lossy(&h.title_name).trim_end_matches('\0').to_string(),
            "game_code": String::from_utf8_lossy(&h.game_code).to_string(),
            "maker_code": String::from_utf8_lossy(&h.maker_code).to_string(),
            "is_rom_code": h.is_rom_code,
            "machine_code": h.machine_code,
            "device_type": h.device_type,
            "ex_lsi_id": h.ex_lsi_id,
            "soft_version": h.soft_version,
            "complement": h.complement,
            "module_id": {"raw": m.raw, "bit_id": m.bit_id(), "number_id": m.number_id(),
                          "disable_ex_lsi_id": m.disable_ex_lsi_id(), "clear_bits": clear},
            "logo_hash": formatkit_corpus_test::hash_bytes(&h.nintendo_logo),
            "roundtrip_ok": roundtrip_ok,
            "coverage": cov,
        });
        with_file_hash(d, bytes)
    }
}

struct Pulse;

impl Digest for Pulse {
    fn digest(&self, bytes: &[u8], _args: &Args) -> formatkit_core::Result<serde_json::Value> {
        let p = PulseState::parse(bytes).map_err(|e| malformed("parse", e))?;
        if bytes.len() != PULSE_STATE_SIZE {
            return Err(malformed("size", bytes.len()));
        }
        let mut cov = BTreeSet::new();
        cov.insert(format!("pulses:{}", p.pulse_num));
        cov.insert(format!(
            "repeat:{}",
            if p.repeat_num == 0 {
                "forever"
            } else {
                "counted"
            }
        ));
        let check = match p.check() {
            None => "ok".to_string(),
            Some(PulseRule::PulseNum) => "pulse-num".into(),
            Some(PulseRule::OnTime(i)) => format!("on-time-{i}"),
            Some(PulseRule::OffTimeBelowOnTime(i)) => format!("off-below-on-{i}"),
            Some(PulseRule::RestTime) => "rest-time".into(),
        };
        cov.insert(format!("rules:{check}"));
        let d = json!({
            "pulse_num": p.pulse_num, "rest_time": p.rest_time, "on_time": p.on_time, "off_time": p.off_time,
            "repeat_num": p.repeat_num, "check": check, "period": p.period(), "duty_permille": p.duty_permille(),
            "roundtrip_ok": p.to_bytes()[..] == bytes[..], "coverage": cov,
        });
        with_file_hash(d, bytes)
    }
}

#[test]
fn slot2_cartridge_header_matches_spec() {
    formatkit_corpus_test::run_dir("slot2-cartridge-header", &Header);
}

#[test]
fn slot2_vib_pulse_matches_spec() {
    formatkit_corpus_test::run_dir("slot2-vib-pulse", &Pulse);
}
