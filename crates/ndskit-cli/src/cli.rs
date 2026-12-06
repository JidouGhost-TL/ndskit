//! Argument grammar (clap v4 derive): `ndskit <verb>` for universal queries and
//! `ndskit <noun> <verb>` for domain operations, plus the pre-standard spellings as
//! hidden commands.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

#[derive(Parser)]
#[command(
    name = "ndskit",
    about = "Nintendo DS format toolkit",
    long_about = "Nintendo DS format toolkit: inspect, detect, extract, decode, verify and \
                  rebuild cartridge images and the formats inside them.",
    disable_version_flag = true,
    after_help = "Examples:\n  ndskit info game.nds\n  ndskit detect file.bin --json\n  \
                  ndskit capabilities --json\n  ndskit archive list game.nds\n  \
                  ndskit assets export game.nds -o out/ --verify\n  \
                  ndskit rom rebuild game.nds -o work/ --log log.json"
)]
pub struct Cli {
    /// Print the version; with --json, the build identity (formatkit.build-identity.v1).
    #[arg(short = 'V', long = "version")]
    pub version: bool,
    #[command(flatten)]
    pub global: Global,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Args)]
pub struct Global {
    /// Emit one deterministic JSON object on stdout (errors as JSON on stderr).
    #[arg(long, global = true)]
    pub json: bool,
    /// Emit newline-delimited JSON rows (listings and scans).
    #[arg(long, global = true, conflicts_with = "json")]
    pub jsonl: bool,
    /// Suppress informational summaries of commands that write files.
    #[arg(short, long, global = true)]
    pub quiet: bool,
}

#[derive(Subcommand)]
pub enum Command {
    /// Inspect a cartridge image or any file inside one and print normalized metadata.
    Info { path: PathBuf },
    /// Identify the format of a file by magic and structure.
    Detect { path: PathBuf },
    /// Print the capability manifest (formatkit.capabilities.v1) generated from code.
    Capabilities {
        /// Print CAPABILITIES.md instead.
        #[arg(long)]
        markdown: bool,
    },
    /// Cartridge filesystem: list and extract files.
    #[command(subcommand)]
    Archive(ArchiveCmd),
    /// Whole-image asset export with round-trip verification.
    Assets(AssetsArgs),
    /// Backup-memory saves: inspect, verify, read and write fields, fix checksums.
    #[command(subcommand)]
    Save(SaveCmd),
    /// Text resources: extract strings, check glyph coverage, replace strings.
    #[command(subcommand)]
    Text(TextCmd),
    /// Binary patches (IPS, BPS, UPS).
    #[command(subcommand)]
    Patch(PatchCmd),
    /// Executable modules: expand the ARM9/ARM7 modules and overlays as loaded.
    #[command(subcommand)]
    Code(CodeCmd),
    /// Sound data: inspect and decode (WAV, MIDI, JSON); render sequences to WAV.
    #[command(subcommand)]
    Audio(AudioCmd),
    /// Palettes, characters, screens, cells, textures, models, fonts: inspect and export.
    #[command(subcommand)]
    Gfx(MediaCmd),
    /// Movie containers: inspect and export.
    #[command(subcommand)]
    Video(MediaCmd),
    /// Cartridge image: header, static layer, unpack/pack/rebuild, trim.
    #[command(subcommand)]
    Rom(RomCmd),
    #[command(flatten)]
    Legacy(Legacy),
}

#[derive(Subcommand)]
pub enum ArchiveCmd {
    /// List the filesystem: a name tree with sizes and overlays, or --flat rows.
    List {
        path: PathBuf,
        /// One tab-separated row per file (id, kind, start, end, size, path).
        #[arg(long)]
        flat: bool,
    },
    /// Extract every file (files/, overlay9/, overlay7/) or one subtree.
    Extract {
        path: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        /// Only this file or directory (an FNT path such as /data/sub).
        #[arg(long = "path", value_name = "FNT_PATH")]
        member: Option<String>,
        #[arg(long)]
        force: bool,
    },
}

/// Options of the asset walk.
#[derive(Args, Clone)]
pub struct AssetOpts {
    /// Re-encode every decoded object and record whether it is byte-identical.
    #[arg(long)]
    pub verify: bool,
    /// Decode threads (default: up to 4).
    #[arg(short = 'j', long)]
    pub jobs: Option<usize>,
    /// PNG compression level 1-10 (default 9).
    #[arg(long)]
    pub png_level: Option<u8>,
    /// Also write per-frame sampled joint-animation JSON (large).
    #[arg(long)]
    pub anim_frames: bool,
    /// Also store raw bytes that are in the image.
    #[arg(long, conflicts_with = "no_raw")]
    pub raw_all: bool,
    /// Never store raw bytes.
    #[arg(long)]
    pub no_raw: bool,
    /// Pairings found in the program code (JSON `pairs`), merged over name pairings.
    #[arg(long, value_name = "FILE")]
    pub pairing: Option<PathBuf>,
}

#[derive(Args)]
pub struct ExportArgs {
    /// A cartridge image, or one file (archives are recursed into).
    pub path: PathBuf,
    #[arg(short, long)]
    pub output: PathBuf,
    #[arg(long)]
    pub force: bool,
    #[command(flatten)]
    pub opts: AssetOpts,
}

#[derive(Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct AssetsArgs {
    #[command(subcommand)]
    pub command: Option<AssetsCmd>,
    #[arg(hide = true)]
    pub rom: Option<PathBuf>,
    #[arg(hide = true)]
    pub out: Option<PathBuf>,
    #[command(flatten)]
    pub opts: AssetOpts,
}

#[derive(Subcommand)]
pub enum AssetsCmd {
    /// Export every object: assets.jsonl, export/, raw/, summary.json.
    Export(ExportArgs),
}

#[derive(Subcommand)]
pub enum MediaCmd {
    /// Identify and decode one file without writing anything.
    Info { path: PathBuf },
    /// Decode one file (and everything inside it) to neutral exports.
    #[command(visible_alias = "decode")]
    Export(ExportArgs),
}

#[derive(Subcommand)]
pub enum AudioCmd {
    /// Identify and decode one file without writing anything.
    Info { path: PathBuf },
    /// Decode one file (and everything inside it) to neutral exports.
    #[command(visible_alias = "decode")]
    Export(ExportArgs),
    /// Play one sequence of an SDAT through the NitroSDK SND driver emulation and write WAV.
    Render(RenderArgs),
}

#[derive(Args)]
#[command(
    after_help = "The sequencer is byte-exact against the retail ARM7 driver (per-tick \
                  register state); the PCM mix is a model of the DS sound hardware, not a \
                  capture.\n\nExamples:\n  ndskit audio render game.nds -o bgm.wav\n  \
                  ndskit audio render sound_data.sdat --seq SEQ_BGM_TITLE -o title.wav\n  \
                  ndskit audio render game.nds --sdat 1 --seq 3:0 -o se.wav --seconds 10"
)]
pub struct RenderArgs {
    /// A cartridge image or an SDAT file.
    pub path: PathBuf,
    /// Output WAV (stereo, 16-bit, 32728 Hz).
    #[arg(short, long)]
    pub output: PathBuf,
    /// SEQ index or symbol name, or SEQARC:INDEX (default: the first SEQ with a bank).
    #[arg(long)]
    pub seq: Option<String>,
    /// Which SDAT of a cartridge image (filesystem order, from 0).
    #[arg(long, default_value_t = 0)]
    pub sdat: usize,
    /// Stop after this many seconds if the sequence has not ended (loops never end).
    #[arg(long, default_value_t = 60.0)]
    pub seconds: f64,
    /// Driver generation: auto (from the image's ARM7 module), nitro2 or nitro4.
    #[arg(long, default_value = "auto", value_parser = ["auto", "nitro2", "nitro4"])]
    pub driver: String,
    /// Scale the output to a -1 dBFS peak (the raw mix is at hardware level).
    #[arg(long)]
    pub normalize: bool,
    /// Also write the per-tick sound-register states (0x120 bytes per tick).
    #[arg(long, value_name = "FILE")]
    pub registers: Option<PathBuf>,
    #[arg(long)]
    pub force: bool,
}

#[derive(Subcommand)]
pub enum SaveCmd {
    /// Size, device class, and which map's layout matches.
    Info {
        file: PathBuf,
        /// A field map (ndskit.save-map/1 JSON) or a directory of maps.
        #[arg(long, conflicts_with = "def")]
        map: Option<String>,
        /// A save definition (ndskit.save-def/1) or a bare save-constraint document.
        #[arg(long)]
        def: Option<String>,
    },
    /// Every check, unit by unit; exit 1 when the save would be rejected.
    Verify {
        file: PathBuf,
        #[arg(long, conflicts_with = "def")]
        map: Option<String>,
        /// A save definition (ndskit.save-def/1) or a bare save-constraint document.
        #[arg(long)]
        def: Option<String>,
    },
    /// Field values with their covering checksums and value rules.
    Get {
        file: PathBuf,
        #[arg(long, conflicts_with = "def")]
        map: Option<String>,
        /// A save definition (ndskit.save-def/1) or a bare save-constraint document.
        #[arg(long)]
        def: Option<String>,
        /// Field ids (`path` or `path[instance]`); all fields when omitted.
        fields: Vec<String>,
    },
    /// Write fields, then recompute checksums unless --no-fix.
    Set {
        file: PathBuf,
        #[arg(long, conflicts_with = "def")]
        map: Option<String>,
        /// A save definition (ndskit.save-def/1) or a bare save-constraint document.
        #[arg(long)]
        def: Option<String>,
        #[arg(short, long, visible_alias = "out")]
        output: PathBuf,
        /// `<field>=<value>` assignments.
        #[arg(required = true)]
        assigns: Vec<String>,
        #[arg(long)]
        no_fix: bool,
        /// With --def: write values that break the definition's value rules.
        #[arg(long)]
        ignore_rules: bool,
        #[arg(long)]
        force: bool,
    },
    /// Recompute every checksum.
    Fix {
        file: PathBuf,
        #[arg(long, conflicts_with = "def")]
        map: Option<String>,
        /// A save definition (ndskit.save-def/1) or a bare save-constraint document.
        #[arg(long)]
        def: Option<String>,
        #[arg(short, long, visible_alias = "out")]
        output: PathBuf,
        #[arg(long)]
        force: bool,
    },
    /// A save-map/1 field map as a save definition (ndskit.save-def/1).
    Migrate {
        #[arg(long)]
        map: String,
        #[arg(long)]
        title_key: String,
        /// A natural save to bind field instances and checks to absolute offsets.
        #[arg(long)]
        natural: Option<PathBuf>,
        #[arg(short, long, visible_alias = "out")]
        output: PathBuf,
        #[arg(long)]
        force: bool,
    },
    /// The cross-kit save-constraint document of a definition.
    Constraints {
        #[arg(long)]
        def: String,
    },
}

#[derive(Subcommand)]
pub enum TextCmd {
    /// List the strings of one text resource with the keys `replace` uses.
    Extract {
        rom: PathBuf,
        /// FNT path, optionally followed by `#member` segments into NARC archives.
        path: String,
        /// Container: auto, bmg, gnal, strl, offtab[:encoding], text:<encoding>.
        #[arg(long)]
        format: Option<String>,
    },
    /// The characters of a text a font cannot draw.
    Glyphs {
        rom: PathBuf,
        /// FNT path of an NFTR font.
        font: String,
        text: String,
    },
    /// Apply a plan of string edits, rebuild the image and prove each edit.
    Replace {
        rom: PathBuf,
        plan: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        /// Write the patch report here instead of stdout.
        #[arg(long)]
        report: Option<PathBuf>,
        #[arg(long)]
        allow_missing_glyphs: bool,
        #[arg(long)]
        force: bool,
    },
    #[command(hide = true)]
    Show {
        rom: PathBuf,
        path: String,
        container: Option<String>,
    },
    #[command(hide = true)]
    Patch {
        rom: PathBuf,
        out: PathBuf,
        plan: PathBuf,
        #[arg(long)]
        report: Option<PathBuf>,
        #[arg(long)]
        allow_missing_glyphs: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum PatchFormat {
    Bps,
    Ips,
    Ups,
}

impl PatchFormat {
    pub fn name(self) -> &'static str {
        match self {
            PatchFormat::Bps => "bps",
            PatchFormat::Ips => "ips",
            PatchFormat::Ups => "ups",
        }
    }
}

#[derive(Subcommand)]
pub enum PatchCmd {
    /// Apply a patch (format from its magic unless --format), or with --verified a micro-patch of the
    /// verified registry (chosen by --id or by the source's SHA-256).
    Apply {
        source: PathBuf,
        #[arg(required_unless_present = "verified")]
        patch: Option<PathBuf>,
        /// Apply a verified registry micro-patch instead of a patch file.
        #[arg(long, conflicts_with_all = ["patch", "format"])]
        verified: bool,
        /// Registry id (with --verified); default: the entry whose base is the source's SHA-256 (refused when several apply).
        #[arg(long, requires = "verified")]
        id: Option<String>,
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long, value_enum)]
        format: Option<PatchFormat>,
        /// Read the written file back and compare.
        #[arg(long)]
        verify: bool,
        #[arg(long)]
        force: bool,
    },
    /// Create a patch from a source and a target.
    Create {
        source: PathBuf,
        target: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long, value_enum, default_value = "bps")]
        format: PatchFormat,
        /// Apply the new patch to the source and compare with the target.
        #[arg(long)]
        verify: bool,
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
pub enum CodeCmd {
    /// arm9.bin (expanded), arm7.bin, overlay9/, overlay7/ and code.json.
    Unpack {
        rom: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long)]
        force: bool,
    },
    /// One overlay's RAM image (expanded when compressed).
    Overlay {
        rom: PathBuf,
        id: u32,
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long)]
        arm7: bool,
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
pub enum RomCmd {
    /// Header fields, CRC checks and the release key.
    Info { rom: PathBuf },
    /// The static research layer: header.json, files.jsonl, overlays.json, manifest.json.
    Static {
        rom: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long)]
        force: bool,
    },
    /// Take the image apart into manifest.json and content-addressed parts/.
    Unpack {
        rom: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long)]
        force: bool,
    },
    /// Rebuild an image from an unpacked directory alone.
    Pack {
        dir: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        /// 1: stored streams and leaves; 2: every leaf and stream re-encoded.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=2))]
        level: u8,
        #[arg(short = 'j', long)]
        jobs: Option<usize>,
        #[arg(long)]
        force: bool,
    },
    /// Unpack, pack at both levels and compare each with the input.
    Rebuild {
        rom: PathBuf,
        /// Working directory.
        #[arg(short, long)]
        output: PathBuf,
        /// Write the JSON log here.
        #[arg(long)]
        log: Option<PathBuf>,
        #[arg(short = 'j', long)]
        jobs: Option<usize>,
        /// Keep parts/, manifest.json and level2.nds.
        #[arg(long)]
        keep: bool,
        #[arg(long)]
        force: bool,
    },
    /// Cut the image to its used length (header "application final ROM offset").
    Trim {
        rom: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        /// Parse the trimmed image and check every file lies inside it.
        #[arg(long)]
        verify: bool,
        #[arg(long)]
        force: bool,
    },
}

/// Pre-standard spellings kept for existing scripts.
#[derive(Subcommand)]
pub enum Legacy {
    #[command(hide = true)]
    Ls {
        rom: PathBuf,
        #[arg(long)]
        flat: bool,
    },
    #[command(hide = true)]
    Extract {
        rom: PathBuf,
        out: PathBuf,
        path: Option<String>,
    },
    #[command(hide = true)]
    DumpStatic { rom: PathBuf, out: PathBuf },
    #[command(hide = true)]
    UnpackCode { rom: PathBuf, out: PathBuf },
    #[command(hide = true)]
    DecompressOverlay {
        rom: PathBuf,
        id: String,
        out: PathBuf,
        #[arg(long)]
        arm7: bool,
    },
    #[command(hide = true)]
    UnpackAll { rom: PathBuf, dir: PathBuf },
    #[command(hide = true)]
    PackAll {
        dir: PathBuf,
        out: PathBuf,
        #[arg(long, default_value_t = 1)]
        level: u8,
        #[arg(long)]
        jobs: Option<usize>,
    },
    #[command(hide = true)]
    Rebuild {
        rom: PathBuf,
        dir: PathBuf,
        #[arg(long)]
        log: Option<PathBuf>,
        #[arg(long)]
        jobs: Option<usize>,
        #[arg(long)]
        keep: bool,
    },
}
