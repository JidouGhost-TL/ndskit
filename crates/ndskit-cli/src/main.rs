//! `ndskit` command line: argument parsing, output rendering and exit codes over the
//! operations in the `ndskit` library (GameTL canonical kit CLI grammar).
#![forbid(unsafe_code)]

mod cli;

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;

use clap::Parser;
use ndskit::fs::Processor;
use ndskit::Report;
use serde_json::{json, Value};

use cli::*;

/// A failed command: a stable code for the JSON envelope, the message, the exit status.
#[derive(Debug)]
pub struct Failure {
    code: &'static str,
    message: String,
    exit: u8,
}

impl Failure {
    fn runtime(message: impl Into<String>) -> Self {
        let message = message.into();
        let code = if message.contains("os error") {
            "io_error"
        } else {
            "runtime_error"
        };
        Self {
            code,
            message,
            exit: 1,
        }
    }

    fn with_code(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            exit: 1,
        }
    }

    fn usage(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            exit: 2,
        }
    }
}

impl From<String> for Failure {
    fn from(m: String) -> Self {
        Self::runtime(m)
    }
}

type R<T> = Result<T, Failure>;

/// How a command's report is rendered.
#[derive(Clone, Copy)]
struct Render {
    json: bool,
    jsonl: bool,
    quiet: bool,
}

/// Write to stdout, treating a closed pipe (e.g. `| head`) as success.
fn emit(text: &str) -> R<()> {
    match std::io::stdout().lock().write_all(text.as_bytes()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => {
            Err(Failure::runtime(e.to_string()))
        }
        _ => Ok(()),
    }
}

/// Print a report. `rows` names the JSON array streamed by `--jsonl`; `product` marks
/// commands whose product is files, whose summary text `--quiet` drops.
fn show(report: Report, r: Render, rows: Option<&str>, product: bool) -> R<()> {
    if r.jsonl {
        let items: Vec<&Value> = match rows.map(|k| &report.json[k]) {
            Some(Value::Array(a)) => a.iter().collect(),
            _ => match &report.json {
                Value::Array(a) => a.iter().collect(),
                v => vec![v],
            },
        };
        let mut s = String::new();
        for v in items {
            s.push_str(&serde_json::to_string(v).unwrap_or_default());
            s.push('\n');
        }
        emit(&s)?;
    } else if r.json {
        emit(&format!(
            "{}\n",
            serde_json::to_string_pretty(&report.json).unwrap_or_default()
        ))?;
    } else if !(r.quiet && product) {
        emit(&report.text)?;
    }
    match report.failure {
        Some(f) => Err(Failure::with_code("verification_failed", f)),
        None => Ok(()),
    }
}

/// Refuse to overwrite an existing file, or write into a non-empty directory, unless
/// `--force` was given.
fn guard(path: &Path, force: bool) -> R<()> {
    if force {
        return Ok(());
    }
    let occupied = if path.is_dir() {
        std::fs::read_dir(path)
            .map(|mut d| d.next().is_some())
            .unwrap_or(true)
    } else {
        path.exists()
    };
    if occupied {
        return Err(Failure::usage(
            "refused_overwrite",
            format!("{} exists; pass --force to overwrite it", path.display()),
        ));
    }
    Ok(())
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn write_out(path: &Path, bytes: &[u8]) -> R<()> {
    std::fs::write(path, bytes).map_err(|e| Failure::runtime(format!("{}: {e}", path.display())))
}

fn read(path: &Path) -> R<Vec<u8>> {
    std::fs::read(path).map_err(|e| Failure::runtime(format!("{}: {e}", path.display())))
}

fn jobs(j: Option<usize>) -> usize {
    j.unwrap_or_else(ndskit::rebuild::default_jobs).clamp(1, 64)
}

fn asset_opts(a: &AssetOpts, verify: bool) -> ndskit::assets::Opts {
    use ndskit::assets::RawPolicy;
    let mut o = ndskit::assets::Opts {
        verify: verify || a.verify,
        anim_frames: a.anim_frames,
        pairing: a.pairing.clone(),
        ..Default::default()
    };
    if let Some(j) = a.jobs {
        o.jobs = j.clamp(1, 64);
    }
    if let Some(l) = a.png_level {
        o.png_level = l.clamp(1, 10);
    }
    o.raw = if a.no_raw {
        RawPolicy::None
    } else if a.raw_all {
        RawPolicy::All
    } else {
        RawPolicy::Derived
    };
    o
}

// ---------------------------------------------------------------------------------------
// Universal commands

/// Human rendering of [`ndskit::assets::inspect`] facts.
fn facts_text(name: &str, f: &Value) -> String {
    let mut out = format!("file         {name}\n");
    for k in [
        "size",
        "signature",
        "format",
        "compression",
        "decoder",
        "status",
        "reproduces",
        "objects_below",
    ] {
        let v = &f[k];
        if !v.is_null() {
            let v = v
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v.to_string());
            out.push_str(&format!("{k:<12} {v}\n"));
        }
    }
    for e in f["errors"].as_array().into_iter().flatten() {
        out.push_str(&format!("error        {}\n", e.as_str().unwrap_or("")));
    }
    if !f["info"].is_null() {
        out.push_str(&format!("info         {}\n", f["info"]));
    }
    out
}

fn info(path: &Path, r: Render) -> R<()> {
    let data = read(path)?;
    if ndskit::rom_tool::is_cartridge(&data) {
        return show(ndskit::rom_tool::info_bytes(&data)?, r, None, false);
    }
    let facts = ndskit::assets::inspect(&s(path), &data);
    let decoded = matches!(
        facts["status"].as_str(),
        Some("decoded" | "container" | "framed")
    );
    if !decoded {
        // A header that parses with failing checksums is still shown as a header.
        if let Ok(rep) = ndskit::rom_tool::info_bytes(&data) {
            return show(rep, r, None, false);
        }
        return Err(Failure::with_code(
            "unrecognized_format",
            format!(
                "{}: no format recognized (signature {})",
                path.display(),
                facts["signature"].as_str().unwrap_or("?")
            ),
        ));
    }
    let text = facts_text(&s(path), &facts);
    show(Report::new(text, facts), r, None, false)
}

fn detect(path: &Path, r: Render) -> R<()> {
    let data = read(path)?;
    let d = ndskit::detect::detect(&s(path), &data);
    let text = match d["selected"].as_str() {
        Some(id) => format!("{id}\t{}\n", d["evidence"].as_str().unwrap_or("")),
        None => format!(
            "unknown\tsignature {}\n",
            d["signature"].as_str().unwrap_or("?")
        ),
    };
    let known = !d["selected"].is_null();
    show(Report::new(text, d), r, None, false)?;
    if known {
        Ok(())
    } else {
        Err(Failure::with_code(
            "unrecognized_format",
            format!("{}: no format recognized", path.display()),
        ))
    }
}

fn capabilities(markdown: bool, r: Render) -> R<()> {
    let version = env!("CARGO_PKG_VERSION");
    if markdown {
        return emit(&ndskit::catalog::markdown("ndskit", version));
    }
    let m = ndskit::catalog::manifest("ndskit", version);
    let mut text = String::new();
    for f in m["formats"].as_array().into_iter().flatten() {
        let caps: Vec<&str> = f["capabilities"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        text.push_str(&format!(
            "{:<34} tier {}  {}\n",
            f["id"].as_str().unwrap_or(""),
            f["tier"],
            caps.join(",")
        ));
    }
    text.push_str(&format!(
        "{} formats; tiers {}\n",
        m["summary"]["formats"], m["summary"]["by_tier"]
    ));
    show(Report::new(text, m), r, Some("formats"), false)
}

fn build_identity() -> Value {
    let commit = env!("NDSKIT_GIT_COMMIT");
    json!({
        "schema": "formatkit.build-identity.v1",
        "tool": "ndskit",
        "version": env!("CARGO_PKG_VERSION"),
        "git_commit": if commit.is_empty() { Value::Null } else { json!(commit) },
        "git_dirty": env!("NDSKIT_GIT_DIRTY") == "true",
        "formatkit_version": ndskit::catalog::FORMATKIT_VERSION,
        "target": env!("NDSKIT_TARGET"),
        "profile": env!("NDSKIT_PROFILE"),
    })
}

// ---------------------------------------------------------------------------------------
// Nouns

/// Categories each media noun accepts.
fn noun_accepts(noun: &str, category: ndskit::catalog::Category) -> bool {
    use ndskit::catalog::Category::*;
    match noun {
        "gfx" => matches!(category, Gfx | Model | Animation | Font),
        "audio" => matches!(category, Audio),
        "video" => matches!(category, Video),
        _ => true,
    }
}

/// The catalog categories of the format `facts` names.
fn categories_of(facts: &Value) -> Vec<ndskit::catalog::Category> {
    let mut c: Vec<_> = [facts["format"].as_str(), facts["signature"].as_str()]
        .into_iter()
        .flatten()
        .flat_map(ndskit::catalog::by_signature)
        .map(|e| e.category)
        .collect();
    c.dedup();
    c
}

fn media(noun: &'static str, cmd: MediaCmd, r: Render) -> R<()> {
    let (path, export) = match cmd {
        MediaCmd::Info { path } => (path, None),
        MediaCmd::Export(e) => (e.path.clone(), Some(e)),
    };
    let data = read(&path)?;
    let facts = ndskit::assets::inspect(&s(&path), &data);
    if !categories_of(&facts).iter().any(|c| noun_accepts(noun, *c)) {
        return Err(Failure::with_code(
            "wrong_format",
            format!(
                "{}: format {} is not handled by `ndskit {noun}`",
                path.display(),
                facts["format"].as_str().unwrap_or("?")
            ),
        ));
    }
    match export {
        None => {
            let text = facts_text(&s(&path), &facts);
            show(Report::new(text, facts), r, None, false)
        }
        Some(e) => {
            guard(&e.output, e.force)?;
            let rep = ndskit::assets::run(&s(&path), &s(&e.output), &asset_opts(&e.opts, false))?;
            let failure = single_file_failure(&rep.json);
            show(rep, r, None, true)?;
            failure.map_or(Ok(()), Err)
        }
    }
}

fn audio_render(a: RenderArgs, r: Render) -> R<()> {
    guard(&a.output, a.force)?;
    if let Some(p) = &a.registers {
        guard(p, a.force)?;
    }
    let opts = ndskit::snd_render::RenderOpts {
        seq: a.seq.as_deref().map_or(
            ndskit::snd_render::SeqSel::First,
            ndskit::snd_render::SeqSel::parse,
        ),
        sdat: a.sdat,
        seconds: a.seconds,
        driver: a.driver.clone(),
        normalize: a.normalize,
        registers: a.registers.as_ref().map(|p| s(p)),
    };
    let rep = ndskit::snd_render::render(&s(&a.path), &s(&a.output), &opts)?;
    show(rep, r, None, true)
}

/// Exit status of a one-file `audio`/`gfx`/`video export`: a format failure (exit 1) when
/// no object decoded and at least one failed, or a verification failure when `--verify`
/// found an object that does not re-encode byte-identically. (A whole-image `assets
/// export` keeps walking past per-object errors and records them instead.)
fn single_file_failure(summary: &Value) -> Option<Failure> {
    let n = |k: &str| summary[k].as_u64().unwrap_or(0);
    if n("decoded") == 0 && n("failed") > 0 {
        Some(Failure::with_code(
            "decode_failed",
            format!(
                "no object decoded ({} failed; see assets.jsonl)",
                n("failed")
            ),
        ))
    } else if n("verify_failed") > 0 {
        Some(Failure::with_code(
            "verification_failed",
            format!(
                "{} objects do not re-encode byte-identically",
                n("verify_failed")
            ),
        ))
    } else {
        None
    }
}

fn archive(cmd: ArchiveCmd, r: Render) -> R<()> {
    match cmd {
        ArchiveCmd::List { path, flat } => show(
            ndskit::rom_tool::ls(&s(&path), flat)?,
            r,
            Some("files"),
            false,
        ),
        ArchiveCmd::Extract {
            path,
            output,
            member,
            force,
        } => {
            guard(&output, force)?;
            let rep = ndskit::rom_tool::extract(&s(&path), &s(&output), member.as_deref())?;
            show(rep, r, None, true)
        }
    }
}

fn assets(a: AssetsArgs, r: Render) -> R<()> {
    match a.command {
        Some(AssetsCmd::Export(e)) => {
            guard(&e.output, e.force)?;
            let rep = ndskit::assets::run(&s(&e.path), &s(&e.output), &asset_opts(&e.opts, false))?;
            show(rep, r, None, true)
        }
        // Legacy spelling: `ndskit assets <rom> <outdir> [options]`.
        None => {
            let (Some(rom), Some(out)) = (a.rom, a.out) else {
                return Err(Failure::usage(
                    "usage",
                    "usage: ndskit assets export <rom> -o <dir> [--verify] [-j N] ...",
                ));
            };
            let rep = ndskit::assets::run(&s(&rom), &s(&out), &asset_opts(&a.opts, false))?;
            show(rep, r, None, false)
        }
    }
}

fn save(cmd: SaveCmd, r: Render) -> R<()> {
    use ndskit::save_tool as st;
    match cmd {
        SaveCmd::Info { file, map, def } => match def {
            Some(d) => show(st::def_verify(&s(&file), &d)?, r, None, false),
            None => show(st::info(&s(&file), map.as_deref())?, r, None, false),
        },
        SaveCmd::Verify { file, map, def } => match def {
            Some(d) => show(st::def_verify(&s(&file), &d)?, r, None, false),
            None => show(st::verify(&s(&file), map.as_deref())?, r, None, false),
        },
        SaveCmd::Get {
            file,
            map,
            def,
            fields,
        } => match def {
            Some(d) => show(st::def_get(&s(&file), &d, &fields)?, r, None, false),
            None => show(st::get(&s(&file), map.as_deref(), &fields)?, r, None, false),
        },
        SaveCmd::Set {
            file,
            map,
            def,
            output,
            assigns,
            no_fix,
            ignore_rules,
            force,
        } => {
            guard(&output, force)?;
            let rep = match def {
                Some(d) => st::def_set(&s(&file), &d, &s(&output), &assigns, no_fix, ignore_rules)?,
                None => st::set(&s(&file), map.as_deref(), &s(&output), &assigns, no_fix)?,
            };
            show(rep, r, None, false)
        }
        SaveCmd::Fix {
            file,
            map,
            def,
            output,
            force,
        } => {
            guard(&output, force)?;
            let rep = match def {
                Some(d) => st::def_fix(&s(&file), &d, &s(&output))?,
                None => st::fix(&s(&file), map.as_deref(), &s(&output))?,
            };
            show(rep, r, None, false)
        }
        SaveCmd::Migrate {
            map,
            title_key,
            natural,
            output,
            force,
        } => {
            guard(&output, force)?;
            let nat = natural.as_ref().map(|p| s(p));
            show(
                st::migrate(&map, &title_key, nat.as_deref(), &s(&output))?,
                r,
                None,
                false,
            )
        }
        SaveCmd::Constraints { def } => show(st::def_constraints(&def)?, r, None, false),
    }
}

fn text(cmd: TextCmd, r: Render) -> R<()> {
    use ndskit::text_edit as te;
    match cmd {
        TextCmd::Extract { rom, path, format } => {
            let hint = format.as_deref().unwrap_or("auto");
            show(te::show(&s(&rom), &path, hint)?, r, Some("entries"), false)
        }
        TextCmd::Show {
            rom,
            path,
            container,
        } => show(
            te::show(&s(&rom), &path, container.as_deref().unwrap_or("auto"))?,
            r,
            Some("entries"),
            false,
        ),
        TextCmd::Glyphs { rom, font, text } => {
            show(te::glyphs(&s(&rom), &font, &text)?, r, None, false)
        }
        TextCmd::Replace {
            rom,
            plan,
            output,
            report,
            allow_missing_glyphs,
            force,
        } => {
            guard(&output, force)?;
            let report = report.as_deref().map(s);
            let rep = te::patch(
                &s(&rom),
                &s(&output),
                &s(&plan),
                report.as_deref(),
                allow_missing_glyphs,
            )?;
            show(rep, r, None, false)
        }
        TextCmd::Patch {
            rom,
            out,
            plan,
            report,
            allow_missing_glyphs,
        } => {
            let report = report.as_deref().map(s);
            let rep = te::patch(
                &s(&rom),
                &s(&out),
                &s(&plan),
                report.as_deref(),
                allow_missing_glyphs,
            )?;
            show(rep, r, None, false)
        }
    }
}

fn code(cmd: CodeCmd, r: Render) -> R<()> {
    match cmd {
        CodeCmd::Unpack { rom, output, force } => {
            guard(&output, force)?;
            show(
                ndskit::code::unpack_code(&s(&rom), &s(&output))?,
                r,
                None,
                true,
            )
        }
        CodeCmd::Overlay {
            rom,
            id,
            output,
            arm7,
            force,
        } => {
            guard(&output, force)?;
            let p = if arm7 {
                Processor::Arm7
            } else {
                Processor::Arm9
            };
            show(
                ndskit::code::decompress_overlay(&s(&rom), id, &s(&output), p)?,
                r,
                None,
                true,
            )
        }
    }
}

fn rom(cmd: RomCmd, r: Render) -> R<()> {
    use ndskit::rebuild as rb;
    match cmd {
        RomCmd::Info { rom } => show(ndskit::rom_tool::info(&s(&rom))?, r, None, false),
        RomCmd::Static { rom, output, force } => {
            guard(&output, force)?;
            show(
                ndskit::dump::dump_static(&s(&rom), &s(&output))?,
                r,
                None,
                true,
            )
        }
        RomCmd::Unpack { rom, output, force } => {
            guard(&output, force)?;
            show(rb::unpack_all(&s(&rom), &s(&output))?, r, None, true)
        }
        RomCmd::Pack {
            dir,
            output,
            level,
            jobs: j,
            force,
        } => {
            guard(&output, force)?;
            show(
                rb::pack_all(&s(&dir), &s(&output), level, jobs(j))?,
                r,
                None,
                true,
            )
        }
        RomCmd::Rebuild {
            rom,
            output,
            log,
            jobs: j,
            keep,
            force,
        } => {
            guard(&output, force)?;
            if let Some(l) = &log {
                guard(l, force)?;
            }
            let log = log.as_deref().map(s);
            let rep = rb::rebuild(&s(&rom), &s(&output), log.as_deref(), jobs(j), keep)?;
            show(rep, r, None, false)
        }
        RomCmd::Trim {
            rom,
            output,
            verify,
            force,
        } => {
            guard(&output, force)?;
            show(
                ndskit::rom_tool::trim(&s(&rom), &s(&output), verify)?,
                r,
                None,
                false,
            )
        }
    }
}

fn patch(cmd: PatchCmd, r: Render) -> R<()> {
    match cmd {
        PatchCmd::Apply {
            source,
            patch,
            verified,
            id,
            output,
            format,
            verify,
            force,
        } => {
            guard(&output, force)?;
            let (bytes, rep) = match (verified, patch) {
                (true, _) => ndskit::patch_tool::apply_verified(&s(&source), id.as_deref())?,
                (false, Some(patch)) => ndskit::patch_tool::apply(
                    &s(&source),
                    &s(&patch),
                    format.map(PatchFormat::name),
                )?,
                (false, None) => {
                    return Err(Failure::with_code(
                        "usage",
                        "a PATCH file or --verified is required",
                    ))
                }
            };
            write_out(&output, &bytes)?;
            if verify && read(&output)? != bytes {
                return Err(Failure::with_code(
                    "verification_failed",
                    "written file differs from the patched image",
                ));
            }
            show(rep, r, None, false)
        }
        PatchCmd::Create {
            source,
            target,
            output,
            format,
            verify,
            force,
        } => {
            guard(&output, force)?;
            let (bytes, rep) = ndskit::patch_tool::create(&s(&source), &s(&target), format.name())?;
            write_out(&output, &bytes)?;
            if verify {
                let (applied, _) =
                    ndskit::patch_tool::apply(&s(&source), &s(&output), Some(format.name()))?;
                if applied != read(&target)? {
                    return Err(Failure::with_code(
                        "verification_failed",
                        "applying the new patch does not reproduce the target",
                    ));
                }
            }
            show(rep, r, None, false)
        }
    }
}

// ---------------------------------------------------------------------------------------
// Legacy spellings (hidden; same arguments, behaviour and output as before)

fn legacy(cmd: Legacy, r: Render) -> R<()> {
    use ndskit::rebuild as rb;
    match cmd {
        Legacy::Ls { rom, flat } => show(
            ndskit::rom_tool::ls(&s(&rom), flat)?,
            r,
            Some("files"),
            false,
        ),
        Legacy::Extract { rom, out, path } => show(
            ndskit::rom_tool::extract(&s(&rom), &s(&out), path.as_deref())?,
            r,
            None,
            false,
        ),
        Legacy::DumpStatic { rom, out } => show(
            ndskit::dump::dump_static(&s(&rom), &s(&out))?,
            r,
            None,
            true,
        ),
        Legacy::UnpackCode { rom, out } => show(
            ndskit::code::unpack_code(&s(&rom), &s(&out))?,
            r,
            None,
            true,
        ),
        Legacy::DecompressOverlay { rom, id, out, arm7 } => {
            let p = if arm7 {
                Processor::Arm7
            } else {
                Processor::Arm9
            };
            let id: u32 = id
                .parse()
                .map_err(|_| Failure::runtime(format!("bad overlay id {id:?}")))?;
            show(
                ndskit::code::decompress_overlay(&s(&rom), id, &s(&out), p)?,
                r,
                None,
                false,
            )
        }
        Legacy::UnpackAll { rom, dir } => show(rb::unpack_all(&s(&rom), &s(&dir))?, r, None, false),
        Legacy::PackAll {
            dir,
            out,
            level,
            jobs: j,
        } => show(
            rb::pack_all(&s(&dir), &s(&out), level, jobs(j))?,
            r,
            None,
            false,
        ),
        Legacy::Rebuild {
            rom,
            dir,
            log,
            jobs: j,
            keep,
        } => {
            let log = log.as_deref().map(s);
            show(
                rb::rebuild(&s(&rom), &s(&dir), log.as_deref(), jobs(j), keep)?,
                r,
                None,
                false,
            )
        }
    }
}

fn run(cli: Cli) -> R<()> {
    let g = &cli.global;
    let r = Render {
        json: g.json,
        jsonl: g.jsonl,
        quiet: g.quiet,
    };
    if cli.version {
        if g.json || g.jsonl {
            let id = build_identity();
            let text = if g.json {
                serde_json::to_string_pretty(&id).unwrap_or_default()
            } else {
                id.to_string()
            };
            return emit(&format!("{text}\n"));
        }
        return emit(&format!("ndskit {}\n", env!("CARGO_PKG_VERSION")));
    }
    let Some(command) = cli.command else {
        return Err(Failure::usage(
            "usage",
            "no command given; see `ndskit --help`",
        ));
    };
    match command {
        Command::Info { path } => info(&path, r),
        Command::Detect { path } => detect(&path, r),
        Command::Capabilities { markdown } => capabilities(markdown, r),
        Command::Archive(c) => archive(c, r),
        Command::Assets(a) => assets(a, r),
        Command::Save(c) => save(c, r),
        Command::Text(c) => text(c, r),
        Command::Patch(c) => patch(c, r),
        Command::Code(c) => code(c, r),
        Command::Audio(c) => match c {
            AudioCmd::Info { path } => media("audio", MediaCmd::Info { path }, r),
            AudioCmd::Export(e) => media("audio", MediaCmd::Export(e), r),
            AudioCmd::Render(a) => audio_render(a, r),
        },
        Command::Gfx(c) => media("gfx", c, r),
        Command::Video(c) => media("video", c, r),
        Command::Rom(c) => rom(c, r),
        Command::Legacy(l) => legacy(l, r),
    }
}

/// Print a failure: plain text, or with `--json`/`--jsonl` the structured envelope.
fn report_failure(f: &Failure, json: bool) {
    if json {
        let env = json!({"ok": false, "error": {"code": f.code, "message": f.message, "exit_code": f.exit}});
        eprintln!("{env}");
    } else {
        eprintln!("{}", f.message);
    }
}

fn main() -> ExitCode {
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let wants_json = argv.iter().any(|a| a == "--json" || a == "--jsonl");
    let _ = ctrlc::set_handler(move || {
        if wants_json {
            eprintln!(
                "{}",
                json!({"ok": false, "error": {"code": "interrupted", "message": "interrupted", "exit_code": 130}})
            );
        }
        std::process::exit(130);
    });
    let cli = match Cli::try_parse_from(&argv) {
        Ok(c) => c,
        Err(e) => {
            use clap::error::ErrorKind;
            if matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) {
                let _ = e.print();
                return ExitCode::SUCCESS;
            }
            if wants_json {
                let rendered = e.render().to_string();
                let first = rendered
                    .lines()
                    .next()
                    .unwrap_or("invalid arguments")
                    .trim_start_matches("error: ")
                    .to_string();
                report_failure(&Failure::usage("usage", first), true);
            } else {
                let _ = e.print();
            }
            return ExitCode::from(2);
        }
    };
    let json = cli.global.json || cli.global.jsonl;
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(f) => {
            report_failure(&f, json);
            ExitCode::from(f.exit)
        }
    }
}
