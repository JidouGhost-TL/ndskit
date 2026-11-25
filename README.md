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
| `nds-compress` | DS compressed-data streams (LZ77, extended LZ77, Huffman, RLE, delta) over formatkit's tagged codecs; strict probe; rule-selectable LZ77/extended LZ77 encoders that reproduce shipped streams; the backward codec of compressed overlays and the ARM9 static module (decode, probe, encode, shipped-stream rules); `nds-fs` decompressor |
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
| `nds-media` | Middleware media containers: Mobiclip MODS, VX, ADX/AHX, Bink, Ogg, RIFF, NITRO-Composer label files; byte-identical write; metadata catalog; Vorbis/RIFF PCM decode |
| `nds-text` | Text: MessageEditor message data (byte-identical write, escaped/JSON/PO export and import), offset-table and other text containers, lossless encodings, encoding detector, string-table finder |
| `nds-save` | Backup-memory saves: container families (block journal, slot records, copy-pair records, CRC-chained blocks, flash directory file system), explicit checksum sites, typed fields from data-file field maps; verify, get/set, fix, byte-identical rewrite |
| `nds-engine-gfx` | Engine-specific image and data files (character, palette, screen, texture and resource containers, wrapped 2D bodies) typed from the retail readers, plus GIF87a/89a; byte-identical write; PNG export |
| `nds-engine-codec` | Engine compression wrappers in front of game files: strict parse, decode and re-encode, with corpus-measured shipped-byte exactness |
| `nds-engine-archive` | Engine archive containers: strict parse, extract, byte-identical repack and build from members |
| `nds-texobj` | Name-tagged texture objects (GX texels with palettes) and their texture-pack containers; layout inferred from the corpus and checked on every file |
| `nds-enginetext` | Engine text formats: tag-record files with embedded binaries, keyword/string statement manifests, converter label-definition headers, comment-led script text; byte-identical write; UTF-8 export |
| `nds-sad` | Engine stream audio with the lowercase `sadl` signature: header, data framing and its IMA-ADPCM codecs; WAV export |
| `nds-onyx` | Serialized resource objects of one 3D engine (palettes, texels, textures, geometry, meshes, scenes, 2D stream objects), version variants chosen by which layout consumes the file |
| `nds-nspace` | `BDL0` model files of one 3D engine: header, model set, name bindings and the standard `TEX0` texture block |
| `ndskit` | Facade re-exporting every format crate (`ndskit::{rom, fs, compress, nitro, narc, banner, g2d, g2d_cell, g2d_legacy, font, g3d, g3d_anim, snd, snd_wave, media, text, save, engine_gfx, engine_codec, engine_archive, texobj, enginetext, sad, onyx, nspace}`) |
| `ndskit-cli` | `ndskit` command-line tool |

## Usage

```sh
cargo run -p ndskit-cli -- info game.nds
cargo run -p ndskit-cli -- ls game.nds            # name tree with sizes, overlays marked
cargo run -p ndskit-cli -- ls game.nds --flat     # id/kind/start/end/size/path, tab-separated
cargo run -p ndskit-cli -- extract game.nds out/  # out/files/..., out/overlay9/, out/overlay7/
cargo run -p ndskit-cli -- extract game.nds out/ /data/sub   # one file or directory
cargo run -p ndskit-cli -- dump-static game.nds out/   # header.json, files.jsonl, overlays.json, manifest.json
cargo run -p ndskit-cli -- unpack-code game.nds out/   # arm9.bin (expanded), arm7.bin, overlay9/ov0000.bin..., code.json
cargo run -p ndskit-cli -- decompress-overlay game.nds 3 ov3.bin [--arm7]
cargo run -p ndskit-cli -- assets game.nds out/ --verify   # every asset: assets.jsonl, export/, raw/, summary.json
cargo run -p ndskit-cli -- unpack-all game.nds dir/       # manifest.json + parts/ (every layer down to objects)
cargo run -p ndskit-cli -- pack-all dir/ out.nds --level 2 # rebuild from the parts alone (1: stored, 2: re-encoded)
cargo run -p ndskit-cli -- rebuild game.nds dir/ --log log.json   # both levels, compared with the input
cargo run -p ndskit-cli -- text show game.nds /path/msg.bin       # decode one text container (auto-detected)
cargo run -p ndskit-cli -- text glyphs game.nds /path/font.NFTR 'text'   # which glyphs a string needs
cargo run -p ndskit-cli -- text patch game.nds out.nds plan.json --report report.json
```

Subcommands: `info`, `ls`, `extract`, `dump-static`, `unpack-code`, `decompress-overlay`,
`assets`, `unpack-all`, `pack-all`, `rebuild`, `text` (`show`, `glyphs`, `patch`) and `save`
(`info`, `verify`, `get`, `set`, `fix`). `ndskit --help` prints the full usage.

`dump-static` writes the static research layer: header facts and CRC checks, every file with
its path and extent, and the overlay tables (load slots, mutually-exclusive overlays, and each
overlay's static-initializer functions, read after expanding compressed overlays).

`unpack-code` writes each executable module as it sits in RAM after loading: the ARM9 static
module expanded as crt0 does, every overlay expanded as `FS_StartOverlay` does, with load
addresses and sizes in `code.json` (for import into a disassembler).

`assets` walks the whole image: the banner, every filesystem file, tagged-compressed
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
`--pairing <file>` merges pairings found in the program code (JSON `pairs` with subject, role, partner, confidence) over the name pairings and records each one's provenance under `pairing.code`. `--jobs N` sets decode threads (default up to 4); `--anim-frames` adds per-frame sampled
joint-animation JSON (large); `--png-level`, `--raw-all`, `--no-raw` tune the output.

`unpack-all` takes an image apart into a manifest and content-addressed parts: an ordered
list of regions covering every byte (header with its layout-derived fields and checksums
zeroed, static modules, name/allocation/overlay tables as structure, banner, files, TWL
regions, and each gap as a fill byte or a raw part), and for every file a node tree of
compression layers, NARC and SDAT archives, runs of NITRO files and nested cartridge images
down to leaf objects. `pack-all` rebuilds the image from that directory alone. Level 1 uses
every stored stream and leaf as stored and rebuilds containers and tables with the format
writers; level 2 re-encodes every leaf through its format crate and every compression
layer with our encoders (`nds_compress::lz` and `backward::EncodeRules` carry the
match-selection rules observed in shipped streams) and places regions again, deriving the
allocation and overlay tables and header fields from the new layout. TWL digests and
signatures are carried, not recomputed. `rebuild` runs both levels and logs, per level,
the SHA-256, the first differing offset and the region that owns it, and the re-encoding
statistics.

```sh
cargo run -p ndskit-cli -- save info game.sav --map maps/          # device class; which map matches
cargo run -p ndskit-cli -- save verify game.sav --map maps/        # every check, unit by unit
cargo run -p ndskit-cli -- save get game.sav --map map.json        # fields, covering checksums, value rules
cargo run -p ndskit-cli -- save set game.sav --map map.json -o out.sav 'opts.volume=3' 'name[0]=ABC'
cargo run -p ndskit-cli -- save fix game.sav --map map.json -o out.sav
```

`save` works on raw backup-device images. `nds-save` carries only the container families;
which family a program uses, its layout parameters and its fields come from a field map
(`ndskit.save-map/1` JSON, see the `nds_save::map` docs), supplied by the user. A field is
reported `unchecked` when the reader accepts any value once the covering checksums are fixed;
`set` recomputes them unless `--no-fix` is given.

Repack (`nds_fs::Repacker`) writes files back into an image. Unmodified files are
reproduced byte for byte; a modified file stays in place when it fits its slot
(its extent plus following padding) and is otherwise appended, 512-byte aligned,
after the last allocated byte. See the `nds_fs::repack` module docs for the full
policy.

No ROM images are included or distributed. Bring your own dumps.

## Building

Rust 1.94.1 (pinned via `rust-toolchain.toml`). The formatkit crates come from crates.io at the
exact versions pinned in the workspace `Cargo.toml`; to build against a local formatkit checkout,
add a `[patch.crates-io]` entry in a local, untracked `.cargo/config.toml`.

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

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
