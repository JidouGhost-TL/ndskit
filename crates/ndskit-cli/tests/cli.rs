//! CLI contract: build identity, exit codes, the JSON error envelope, overwrite guards,
//! the legacy spellings and a synthetic cartridge image (no ROM bytes).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ndskit"))
        .args(args)
        .output()
        .expect("run ndskit")
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn scratch(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn crc16(b: &[u8]) -> u16 {
    let mut c: u16 = 0xFFFF;
    for &x in b {
        c ^= x as u16;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xA001
            } else {
                c >> 1
            };
        }
    }
    c
}

/// A header-only image with valid CRCs and an empty filesystem.
fn synthetic_rom(dir: &Path) -> PathBuf {
    let mut b = vec![0u8; 0x400];
    b[..6].copy_from_slice(b"NDSKIT");
    b[0x0C..0x10].copy_from_slice(b"TSTE");
    b[0x10..0x12].copy_from_slice(b"01");
    b[0x14] = 0;
    // FNT at 0x200: one root directory entry (offset 8, first id 0, 1 directory) + end.
    b[0x40..0x44].copy_from_slice(&0x200u32.to_le_bytes());
    b[0x44..0x48].copy_from_slice(&9u32.to_le_bytes());
    b[0x200..0x204].copy_from_slice(&8u32.to_le_bytes());
    b[0x206..0x208].copy_from_slice(&1u16.to_le_bytes());
    b[0x48..0x4C].copy_from_slice(&0x240u32.to_le_bytes());
    b[0x80..0x84].copy_from_slice(&0x300u32.to_le_bytes());
    let logo = crc16(&b[0xC0..0x15C]);
    b[0x15C..0x15E].copy_from_slice(&logo.to_le_bytes());
    let crc = crc16(&b[..0x15E]);
    b[0x15E..0x160].copy_from_slice(&crc.to_le_bytes());
    let p = dir.join("t.nds");
    std::fs::write(&p, &b).unwrap();
    p
}

#[test]
fn version_json_is_build_identity() {
    let o = run(&["--version", "--json"]);
    assert!(o.status.success());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["schema"], "formatkit.build-identity.v1");
    assert_eq!(v["tool"], "ndskit");
    assert!(v["formatkit_version"].is_string());
    assert!(v["git_dirty"].is_boolean());
    let o = run(&["-V"]);
    assert!(stdout(&o).starts_with("ndskit "));
}

#[test]
fn usage_errors_exit_2_with_envelope() {
    let o = run(&["no-such-command", "--json"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(o.stdout.is_empty());
    let v: Value = serde_json::from_slice(&o.stderr).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["error"]["exit_code"], 2);
    assert_eq!(
        run(&["rom", "pack", "d", "-o", "x", "--level", "3"])
            .status
            .code(),
        Some(2)
    );
    assert_eq!(run(&[]).status.code(), Some(2));
}

#[test]
fn runtime_errors_exit_1_with_envelope() {
    let o = run(&["info", "/nonexistent/file.nds", "--json"]);
    assert_eq!(o.status.code(), Some(1));
    let v: Value = serde_json::from_slice(&o.stderr).unwrap();
    assert_eq!(v["error"]["code"], "io_error");
    assert_eq!(v["error"]["exit_code"], 1);
}

#[test]
fn info_and_detect_a_synthetic_image() {
    let d = scratch("info");
    let rom = synthetic_rom(&d);
    let rom = rom.to_str().unwrap();
    let o = run(&["info", rom]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let t = stdout(&o);
    assert!(t.starts_with("title        NDSKIT\n"), "{t}");
    assert!(t.contains("header crc   0x"));
    assert!(t.lines().any(|l| l.starts_with("release key  TSTE-r0-")));
    let v: Value = serde_json::from_slice(&run(&["info", rom, "--json"]).stdout).unwrap();
    assert_eq!(v["game_code"], "TSTE");
    assert_eq!(v["header_crc16_ok"], true);
    let v: Value = serde_json::from_slice(&run(&["detect", rom, "--json"]).stdout).unwrap();
    assert_eq!(v["selected"], "rom.header");
    // The legacy and noun spellings agree.
    assert_eq!(stdout(&run(&["rom", "info", rom])), t);
    assert_eq!(
        stdout(&run(&["ls", rom, "--flat"])),
        stdout(&run(&["archive", "list", rom, "--flat"]))
    );
}

#[test]
fn unknown_bytes_are_not_detected() {
    let d = scratch("unknown");
    let p = d.join("x.bin");
    std::fs::write(&p, [0x5Au8; 64]).unwrap();
    let o = run(&["detect", p.to_str().unwrap(), "--json"]);
    assert_eq!(o.status.code(), Some(1));
    let o = run(&["info", p.to_str().unwrap(), "--json"]);
    assert_eq!(o.status.code(), Some(1));
    let v: Value = serde_json::from_slice(&o.stderr).unwrap();
    assert_eq!(v["error"]["code"], "unrecognized_format");
}

#[test]
fn outputs_are_not_overwritten_without_force() {
    let d = scratch("force");
    let rom = synthetic_rom(&d);
    let out = d.join("trimmed.nds");
    std::fs::write(&out, b"keep").unwrap();
    let args = [
        "rom",
        "trim",
        rom.to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
    ];
    let o = run(&args);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(std::fs::read(&out).unwrap(), b"keep");
    let mut forced = args.to_vec();
    forced.extend(["--force", "--verify"]);
    let o = run(&forced);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(std::fs::read(&out).unwrap().len(), 0x300);
}

#[test]
fn patch_create_and_apply_round_trip() {
    let d = scratch("patch");
    let src = d.join("a.bin");
    let dst = d.join("b.bin");
    std::fs::write(&src, (0..4096u32).map(|i| i as u8).collect::<Vec<_>>()).unwrap();
    let mut b: Vec<u8> = (0..5000u32).map(|i| (i * 7) as u8).collect();
    b[10] = 0;
    std::fs::write(&dst, &b).unwrap();
    for fmt in ["bps", "ups", "ips"] {
        let patch = d.join(format!("p.{fmt}"));
        let out = d.join(format!("out.{fmt}"));
        let s = |p: &Path| p.to_str().unwrap().to_string();
        let o = run(&[
            "patch",
            "create",
            &s(&src),
            &s(&dst),
            "-o",
            &s(&patch),
            "--format",
            fmt,
            "--verify",
        ]);
        assert!(
            o.status.success(),
            "{fmt}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let o = run(&[
            "patch",
            "apply",
            &s(&src),
            &s(&patch),
            "-o",
            &s(&out),
            "--json",
        ]);
        assert!(
            o.status.success(),
            "{fmt}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(std::fs::read(&out).unwrap(), b, "{fmt}");
    }
}

#[test]
fn patch_apply_verified_refuses_an_unregistered_source() {
    let d = scratch("patch-verified");
    let src = d.join("not-a-registered-rom.bin");
    std::fs::write(&src, b"not a registered image").unwrap();
    let out = d.join("out.bin");
    let s = |p: &Path| p.to_str().unwrap().to_string();
    let o = run(&["patch", "apply", &s(&src), "--verified", "-o", &s(&out)]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("no verified patch"));
    assert!(!out.exists());
    let o = run(&[
        "patch",
        "apply",
        &s(&src),
        "--verified",
        "--id",
        "__nope__",
        "-o",
        &s(&out),
    ]);
    assert!(!o.status.success());
}

#[test]
fn capabilities_lists_verified_patches() {
    let o = run(&["capabilities", "--json"]);
    assert!(o.status.success());
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let list = v["verified_patches"]
        .as_array()
        .expect("verified_patches array");
    assert_eq!(list.len(), ndskit::patch_tool::verified().len());
    for e in list {
        assert_eq!(e["base_sha256"].as_str().unwrap().len(), 64);
        assert_eq!(e["category"], "debug-menu");
    }
}

#[test]
fn capabilities_lists_formats() {
    let o = run(&["capabilities", "--jsonl"]);
    assert!(o.status.success());
    let rows: Vec<Value> = stdout(&o)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(rows.iter().any(|r| r["id"] == "rom.header"));
}

#[test]
fn single_file_export_with_nothing_decoded_exits_1() {
    let d = scratch("media-exit");
    // A NITRO character file whose only block is an empty `CHAR`: identified, not decodable.
    let mut f = b"RGCN".to_vec();
    f.extend_from_slice(&0xFEFFu16.to_le_bytes());
    f.extend_from_slice(&0x0101u16.to_le_bytes());
    f.extend_from_slice(&24u32.to_le_bytes());
    f.extend_from_slice(&16u16.to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(b"RAHC");
    f.extend_from_slice(&8u32.to_le_bytes());
    let path = d.join("x.NCGR");
    std::fs::write(&path, &f).unwrap();
    let out = d.join("out");
    let o = run(&["gfx", "export", path.to_str().unwrap(), "-o", out.to_str().unwrap(), "--json"]);
    assert_eq!(o.status.code(), Some(1), "{}", String::from_utf8_lossy(&o.stderr));
    let summary: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(summary["decoded"], 0);
    let err: Value = serde_json::from_slice(&o.stderr).unwrap();
    assert_eq!(err["error"]["code"], "decode_failed");
}

#[test]
fn audio_render_reports_missing_sdat_and_guards_output() {
    let d = scratch("audio-render");
    let rom = synthetic_rom(&d);
    let out = d.join("o.wav");
    let args = ["audio", "render", rom.to_str().unwrap(), "-o", out.to_str().unwrap()];
    let o = run(&args);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("no SDAT"));
    std::fs::write(&out, b"x").unwrap();
    assert_eq!(run(&args).status.code(), Some(2));
}
