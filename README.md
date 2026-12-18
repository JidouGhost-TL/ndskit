# ndskit

Nintendo DS format toolkit — Rust libraries and a command-line tool for reading
Nintendo DS cartridge images and their contents. Built on
[`formatkit`](https://github.com/JidouGhost-TL/formatkit) foundations, alongside
`gbakit` (Game Boy Advance) and `swankit` (WonderSwan).

**Status: early development (0.1.0, unpublished).** The API will change.

## Crates

| Crate | Purpose |
|---|---|
| `nds-rom` | Checked cartridge header: fields, header/logo CRC-16, release identity |
| `nds-fs` | Cartridge filesystem: FAT, FNT name tree, ARM9/ARM7 overlay tables, extract, byte-identical repack |
| `nds-compress` | DS compressed-data streams (LZ77, extended LZ77, Huffman, RLE, delta) over formatkit's tagged codecs; strict probe; rule-selectable LZ77/extended LZ77 encoders that reproduce shipped streams; an LZO1X encoder reproducing the shipped `1OZL` parse; the backward codec of compressed overlays and the ARM9 static module (decode, probe, encode, shipped-stream rules); `nds-fs` decompressor |
| `nds-nitro` | NITRO-System binary framing: common file header and data blocks |
| `nds-font` | NFTR fonts: glyphs (1–8 bpp), widths, code maps; byte-identical write; PNG sheet, JSON, BDF; text rendering |
| `nds-narc` | NARC archives: strict parse, list/extract, byte-identical write, repacker and builder (named and `-n` forms) |
| `nds-banner` | ROM banner/icon: V1/V2/V3 and DSi animated banners, CRC verify/update, titles, PNG icon and frames |
| `nds-g2d` | G2D images: NCLR/NCPR palettes (incl. compressed), NCGR/NCBR characters (4/8 bpp, 1D/2D, bitmap), NSCR screens (text, affine, bitmap); byte-identical write; PNG export |
| `nds-g2d-cell` | G2D cells and animation: NCER, NANR, NMCR, NMAR, NENR; byte-identical write; JSON and PNG frame export |
| `nds-g2d-legacy` | NITRO-CHARACTER files (NCCG, NCCL, NCSC, NCOB, NCMC), ntexconv raw outputs (.nbfp/.nbfc/.nbfs, .ntft/.ntfp/.ntfi) with shape inference, other NITRO-framed legacy files; byte-identical write; PNG export |
| `nds-g3d` | G3D models and textures: BMD0/BTX0 (MDL0 nodes, SBC, materials, shapes and display lists; TEX0, all texture formats incl. 4×4); byte-identical write; bind-pose evaluation; glTF and PNG export |
| `nds-g3d-anim` | G3D animations: BCA0 joint, BTP0 texture pattern, BTA0 texture SRT, BMA0 material color, BVA0 visibility; byte-identical write; JSON per-frame export; glTF animation |
| `nds-snd` | NITRO-Composer sound data: SDAT archives (symbols, info records, FAT/FILE; list, extract by name, byte-identical repack), SSEQ/SSAR sequence command streams with SMF export, SBNK instrument banks with JSON export |
| `nds-snd-wave` | SWAV, SWAR and STRM over PCM8/PCM16/IMA-ADPCM; byte-identical write; WAV export with loop points |
| `nds-media` | Middleware media containers: Mobiclip MODS, VX, ADX/AHX, Bink, Ogg, RIFF, NITRO-Composer label files, the engine FMV! movie container; byte-identical write; metadata catalog; Vorbis/RIFF PCM decode; Mobiclip/VX video to `.y4m` and audio tracks to WAV via [`mobiclip`](https://crates.io/crates/mobiclip) |
| `nds-text` | Text: MessageEditor message data (byte-identical write, escaped/JSON/PO export and import), offset-table and other text containers, lossless encodings, encoding detector, string-table finder |
| `nds-save` | Backup-memory saves: container families (block journal, slot records, copy-pair records, CRC-chained blocks, flash directory file system), explicit checksum sites, typed fields from data-file field maps; verify, get/set, fix, byte-identical rewrite |
| `nds-wireless` | Local-wireless records: WM parent parameters, beacon game info and the Nintendo beacon vendor element, WM request headers, Download Play beacon fragments (checksum, reassembly into the fixed game info), MB user/game records, chance-encounter headers, distribution date windows; byte-identical write |
| `nds-slot2` | Slot-2 (GBA slot) devices: cartridge header and peripheral ID detection, Rumble Pak pulse patterns |
| `nds-ircard` | Infrared game cards: the card-SPI transport a program uses to reach the IR transceiver (framing, checksum, obfuscation) |
| `nds-engine-gfx` | Engine-specific image and data files (character, palette, screen, texture and resource containers, wrapped 2D bodies, DST1 textures, RCSP/FLAP bitmaps, NFID glyph metrics) typed from the retail readers, plus GIF87a/89a; byte-identical write; PNG export |
| `nds-engine-codec` | Engine compression wrappers in front of game files: strict parse, decode and re-encode, with corpus-measured shipped-byte exactness |
| `nds-lzma` | `no_std` LZMA-alone encoder that reproduces the public-domain LZMA SDK reference encoder byte for byte (optimal parse, `bt2`/`bt4`, any `lc`/`lp`/`pb`, dictionary and fast-byte setting) |
| `nds-engine-archive` | Engine archive containers (ARCH, KAPH, XapA), `.REV` chunk files, sound bind lists, swdl/smdl/sedl sound files, CELL manifests and packs, layout tables: strict parse, extract, byte-identical repack and build from members |
| `nds-texobj` | Name-tagged texture objects (GX texels with palettes) and their texture-pack containers; layout inferred from the corpus and checked on every file |
| `nds-enginetext` | Engine text formats: tag-record files with embedded binaries, keyword/string statement manifests, converter label-definition headers, comment-led script text; byte-identical write; UTF-8 export |
| `nds-sad` | Engine stream audio with the lowercase `sadl` signature: header, data framing and its IMA-ADPCM codecs; WAV export |
| `nds-onyx` | Serialized resource objects of one 3D engine (palettes, texels, textures, geometry, meshes, scenes, 2D stream objects), version variants chosen by which layout consumes the file |
| `nds-nspace` | `BDL0` model files of one 3D engine: header, model set, name bindings and the standard `TEX0` texture block |
| `nds-catalog` | Capability records each format crate contributes (`catalog::FORMATS`), composed into the `formatkit.capabilities.v1` manifest |
| `ndskit-patches` | Generated registry of verified micro-patches (debug-menu enablements under opaque ids, each with base/patch/target SHA-256 and the embedded IPS bytes; a patch applies only to the exact base image); `no_std`, no dependencies; used by `ndskit patch apply --verified` |
| `ndskit` | Facade re-exporting every format crate (`ndskit::{rom, fs, compress, nitro, narc, banner, g2d, g2d_cell, g2d_legacy, font, g3d, g3d_anim, snd, snd_wave, media, text, save, engine_gfx, engine_codec, lzma, engine_archive, texobj, enginetext, sad, onyx, nspace}`) plus the whole-image operations the CLI drives (`ndskit::{assets, rebuild, dump, code, rom_tool, text_edit, save_tool, patch_tool, detect, catalog}`) |
| `ndskit-cli` | `ndskit` command-line tool: a thin clap front end over the `ndskit` library operations |

## Usage

The `ndskit` binary follows the GameTL kit CLI standard: `ndskit <verb>` for universal
queries and `ndskit <noun> <verb>` for domain operations. `ndskit --help` and
`ndskit <noun> --help` print the full grammar. The examples assume `ndskit` is on your
`PATH` (see [Building](#building)); after `cargo build --release` it is
`./target/release/ndskit`. Each example writes to its own output path, because commands refuse
to write into an existing path without `--force`; `file.NCGR`, `/path/msg.bin` and similar are
placeholders for files of your own image.

```sh
ndskit info game.nds                      # header facts, CRC checks, release key (any file: what it is)
ndskit detect file.bin --json             # format by magic and structure, never by extension
ndskit capabilities --json                # formatkit.capabilities.v1 manifest (see CAPABILITIES.md)
ndskit --version --json                   # formatkit.build-identity.v1

ndskit archive list game.nds              # name tree with sizes, overlays marked
ndskit archive list game.nds --flat       # id/kind/start/end/size/path, tab-separated (--jsonl: rows)
ndskit archive extract game.nds -o fs/    # fs/files/..., fs/overlay9/, fs/overlay7/
ndskit archive extract game.nds -o fs-sub/ --path /data/sub   # one file or directory (an FNT path)

ndskit assets export game.nds -o assets/ --verify   # every asset: assets.jsonl, export/, raw/, summary.json
                                                    # (Mobiclip/VX movies: .y4m + one .trackN.wav per audio track)
ndskit gfx info file.NCGR                 # one file: format, decoder, facts, byte-identical rewrite
ndskit gfx export file.NCGR -o gfx/       # one file (and what it contains) to PNG/glTF/JSON
ndskit audio export file.sdat -o audio/   # WAV, MIDI, JSON (alias: audio decode)
ndskit audio render game.nds -o bgm.wav   # play a sequence through the SND driver emulation (nitro-sequencer) to WAV
ndskit video info file.mods

ndskit code unpack game.nds -o code/      # arm9.bin (expanded), arm7.bin, overlay9/ov0000.bin..., code.json
ndskit code overlay game.nds 3 -o ov3.bin [--arm7]

ndskit rom info game.nds
ndskit rom static game.nds -o static/     # header.json, files.jsonl, overlays.json, manifest.json
ndskit rom unpack game.nds -o unpacked/   # manifest.json + parts/ (every layer down to objects)
ndskit rom pack unpacked/ -o out.nds --level 2   # rebuild from the parts alone (1: stored, 2: re-encoded)
ndskit rom rebuild game.nds -o rebuild/ --log log.json   # both levels, compared with the input
ndskit rom trim game.nds -o trimmed.nds --verify     # cut to the used length

ndskit text extract game.nds /path/msg.bin            # one text container (auto-detected; --format bmg|gnal|strl|offtab|text:<enc>)
ndskit text glyphs game.nds /path/font.NFTR 'text'    # which glyphs a string needs
ndskit text replace game.nds plan.json -o out.nds --report report.json

ndskit patch create old.nds new.nds -o fix.bps --format bps --verify
ndskit patch apply old.nds fix.bps -o new.nds
ndskit patch apply game.nds --verified -o patched.nds   # a registry micro-patch (ndskit-patches), by the source's SHA-256 or --id
```

Universal flags: `-o/--output`, `--json` (one JSON object on stdout; on failure a
`{"ok": false, "error": {"code", "message", "exit_code"}}` object on stderr), `--jsonl`
(rows of listings), `--format` (data formats only), `--force` (required to overwrite an
existing file or write into a non-empty directory), `--verify`, `-j/--jobs`, `-q/--quiet`,
`-V/--version`. Exit codes: `0` success, `1` runtime, format or verification failure, `2`
usage error or refused overwrite, `130` interrupted.

The pre-standard spellings (`ls`, `extract`, `dump-static`, `unpack-code`,
`decompress-overlay`, `assets <rom> <out>`, `unpack-all`, `pack-all`, `rebuild`,
`text show`, `text patch`) remain as hidden commands with their original arguments and
output, so existing scripts keep working; they do not apply the `--force` guard.

`rom static` writes the static research layer: header facts and CRC checks, every file with
its path and extent, and the overlay tables (load slots, mutually-exclusive overlays, and each
overlay's static-initializer functions, read after expanding compressed overlays).

`gfx export` decodes one file on its own: a screen (NSCR) or cell file needs the characters and
palette it draws from, so export those through `assets export`, which pairs them across the image.
`audio`, `gfx` and `video export` exit 1 when no object in the file decoded (error code
`decode_failed`) or when `--verify` finds one that does not re-encode byte-identically;
`assets export` records per-object errors in `assets.jsonl` and keeps going.

`code unpack` writes each executable module as it sits in RAM after loading: the ARM9 static
module expanded as crt0 does, every overlay expanded as `FS_StartOverlay` does, with load
addresses and sizes in `code.json` (for import into a disassembler).

`assets export` walks the whole image (given any other file, it walks that file): the banner, every filesystem file, tagged-compressed
streams (and `.blz` backward-LZ files) expanded, and NARC and SDAT archives recursed into.
Each object is identified by signature (by extension for the headerless ntexconv
`.nbf*`/`.ntf*` sets, decoded with `nds-g2d-legacy`'s shape inference) and decoded by its
crate (NITRO-CHARACTER files through their `LINK` names; middleware media through
`nds-media`, with WAV for standard codecs; engine-specific formats and compression wrappers
through the engine crates, which the walk also expands and recurses into; other NITRO-framed files as an exact block
model in JSON), with neutral exports under `export/` named after the object path:
PNG palettes, tilesheets, composed screens, cell and animation-frame atlases, textures and
font sheets; glTF (`.glb`) models, with joint animations attached to a paired model (or a
standalone `.gltf`); WAV waves and streams; MIDI sequences; JSON for structured data (SDAT
info, cells, animations as stored keyframes, banks, font metrics) and BDF fonts.
`assets.jsonl` has one row per object: path, container chain (`{"c":"lz10"}`,
`{"narc":id}`, `{"sdat":fileId}`), signature, decoder, status, export files, pairing (how
screens, cells, models and animations were matched to the files they render from, with a
confidence) and errors; errors never stop the walk. Objects whose bytes are in the ROM
record their offset; decompressed objects are kept under `raw/`, deduplicated by SHA-256.
`--verify` re-encodes every decoded object and records whether it is byte-identical.
`--pairing <file>` merges pairings found in the program code (JSON `pairs` with subject, role, partner, confidence) over the name pairings and records each one's provenance under `pairing.code`. `-j/--jobs N` sets decode threads (default up to 4); `--anim-frames` adds per-frame sampled
joint-animation JSON (large); `--png-level`, `--raw-all`, `--no-raw` tune the output.

`rom unpack` takes an image apart into a manifest and content-addressed parts: an ordered
list of regions covering every byte (header with its layout-derived fields and checksums
zeroed, static modules, name/allocation/overlay tables as structure, banner, files, TWL
regions, and each gap as a fill byte or a raw part), and for every file a node tree of
compression layers, NARC and SDAT archives, runs of NITRO files and nested cartridge images
down to leaf objects. `rom pack` rebuilds the image from that directory alone. Level 1 uses
every stored stream and leaf as stored and rebuilds containers and tables with the format
writers; level 2 re-encodes every leaf through its format crate and every compression
layer with our encoders (`nds_compress::lz` and `backward::EncodeRules` carry the
match-selection rules observed in shipped streams, `nds_engine_codec::layer` the engine
wrappers' shipped policies) and places regions again, deriving the allocation and overlay
tables and header fields from the new layout. A re-encoded stream is used only when it is
byte-identical to the stored one; a stream no policy reproduces is carried as stored and
listed with its reason (`level2.stats.passed_through`), so `identical_reencoded` tells a
fully re-encoded image from one that carried streams. LZMA layers are re-encoded by
`nds-lzma`, a port of the public-domain LZMA SDK reference encoder. zlib streams (plain and
`LMPK`) are re-encoded by [zlib-historic](../zlib-historic): `identify()` finds the release
class and parameters, `deflate()` re-encodes with them, and the log records both
(`zlib-historic stock (zlib 1.2.13..1.4) l9 w15 m8 default`, `zlib-historic legacy-1.0 (zlib
1.0.6..1.0.9) l6 w15 m8 default`); streams from a class its engine does not cover are carried as
`engine-unsupported`.
`nds_compress::deflate::set_engine` adds a zlib engine tried after it. Encoders whose engine
is still to be chosen are hooks. The `1OZL` LZO1X streams are re-encoded by
`nds_compress::lzo1x`, which reproduces the shipped parse (`set_lzo1x_engine` adds an encoder
tried after it); `set_lzma_engine` adds an LZMA encoder tried after the built-in one. TWL digests and
signatures are carried, not recomputed. `rom rebuild` runs both levels and logs, per level,
the SHA-256, the first differing offset and the region that owns it, and the re-encoding
statistics.

```sh
ndskit save info game.sav --map maps/          # device class; which map matches
ndskit save verify game.sav --map maps/        # every check, unit by unit
ndskit save get game.sav --map map.json        # fields, covering checksums, value rules
ndskit save set game.sav --map map.json -o out.sav 'opts.volume=3' 'name[0]=ABC'
ndskit save fix game.sav --map map.json -o out.sav
ndskit save verify game.sav --def def.json     # the same commands over a save definition
ndskit save migrate --map map.json --title-key KEY -o def.json   # field map -> ndskit.save-def/1
ndskit save constraints --def def.json         # the cross-kit save-constraint document
```

`save` works on raw backup-device images. `nds-save` carries only the container families;
which family a program uses, its layout parameters and its fields come from a field map
(`ndskit.save-map/1` JSON, see the `nds_save::map` docs), supplied by the user. A field is
reported `unchecked` when the reader accepts any value once the covering checksums are fixed;
`set` recomputes them unless `--no-fix` is given. `--def` takes a save definition
(`ndskit.save-def/1`, see the `nds_save::def` docs) instead of a field map: one declarative
document with the layout, checks and value rules, run by one generic engine; `save migrate`
converts a field map into one, and `set --ignore-rules` writes values that break its rules.
Besides the schema's checksum algorithms, a definition's `checksum_impl` entries can name
bit-serial (non-augmented) CRC registers, position-weighted sums, Jenkins lookup2, SHA-1 and
HMAC-SHA1 digests and stride-0 sums, and can put a checksum in force only when a marker,
flag bit or slot byte says so, accept any one valid copy of a group (reporting the newest by
a counter), take a covered length from a stored field, follow a stored pointer, or repeat a
checksum over an array of slots or sectors (see the `nds_save::def_ext` docs).
No maps or definitions ship with ndskit.

Repack (`nds_fs::Repacker`) writes files back into an image. Unmodified files are
reproduced byte for byte; a modified file stays in place when it fits its slot
(its extent plus following padding) and is otherwise appended, 512-byte aligned,
after the last allocated byte. See the `nds_fs::repack` module docs for the full
policy.

No ROM images are included or distributed. Bring your own dumps.

## Capabilities

[`CAPABILITIES.md`](CAPABILITIES.md) and [`capabilities.json`](capabilities.json) list every
format with what ndskit does with it (`parse`, `decode`, `reproduce`, `edit`, `author`) and
its verified acceptance tier. Both are generated from the crates' `catalog` modules by
`ndskit capabilities`; a test fails when they drift.

## Building

Rust 1.94.1 (pinned via `rust-toolchain.toml`). The formatkit crates come from crates.io at the
exact versions pinned in the workspace `Cargo.toml`; to build against a local formatkit checkout,
add a `[patch.crates-io]` entry in a local, untracked `.cargo/config.toml`.

```sh
cargo build --release                       # the CLI is ./target/release/ndskit
cargo install --locked --path crates/ndskit-cli   # or put `ndskit` on your PATH (~/.cargo/bin)
cargo test
cargo clippy --all-targets -- -D warnings
```

No other setup, environment variables or network access beyond crates.io is needed, apart
from the sibling checkouts the workspace takes by path (`nitro-sequencer-rs`, `zlib-historic`).

Every library crate is `no_std` + `alloc`, with a default `std` feature for what needs the
host: writing extracted files, the process-wide encoder registries
(`nds_compress::deflate::set_engine`, `nds_engine_codec::layer::set_*_engine`) and Ogg Vorbis
decoding. Depend on a crate with `default-features = false` to drop it. The `ndskit` facade
without `std` is the format-crate re-exports alone; its whole-image operations (the ones the
command line drives) need `std`.
`nds-catalog`, `ndskit-patches`, `nds-nitro`, `nds-sad`, `nds-lzma`, `nds-slot2`, `nds-ircard` and
`nds-wireless` build for bare-metal targets
(`thumbv7em-none-eabi`); the others build on formatkit, which still needs `std`.
`tools/check-no-std.sh` checks every crate with and without `std`.

CI (`.github/workflows/ci.yml`) runs `cargo test`, `cargo clippy -D warnings` and a
capabilities drift check on Linux, macOS and Windows, plus the privacy leak gates. The
pre-commit hook in `.githooks/` runs the same gates locally
(`git config core.hooksPath .githooks`); where the gate tooling is not available,
`tools/privacy-gate.py` is the stand-alone equivalent.

## Local validation (optional)

Unit tests and synthetic fixtures run everywhere with no setup. Real-data
validation uses a caller-managed corpus directory outside the repository, one
subdirectory per format key, each with a `spec.json` of golden digests:

```sh
FORMATKIT_CORPUS_DIR=/path/to/corpus FORMATKIT_CORPUS_REQUIRED=1 \
  tools/run-corpus-safe.sh -p nds-font --test corpus
```

Always go through `tools/run-corpus-safe.sh`; it serializes runs and bounds
their CPU, I/O and time. With `FORMATKIT_CORPUS_DIR` unset every corpus test
skips. See [CONVENTIONS.md](CONVENTIONS.md) for the survey → curate → promote
workflow that builds a corpus.

## License

MIT OR Apache-2.0.
