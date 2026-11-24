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
| `nds-compress` | DS compressed-data streams (LZ77, extended LZ77, Huffman, RLE, delta) over formatkit's tagged codecs; strict probe; the backward codec of compressed overlays and the ARM9 static module (decode, probe, encode); `nds-fs` decompressor |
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
| `ndskit` | Facade re-exporting the format crates |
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
```

`dump-static` writes the static research layer: header facts and CRC checks, every file with
its path and extent, and the overlay tables (load slots, mutually-exclusive overlays, and each
overlay's static-initializer functions, read after expanding compressed overlays).

`unpack-code` writes each executable module as it sits in RAM after loading: the ARM9 static
module expanded as crt0 does, every overlay expanded as `FS_StartOverlay` does, with load
addresses and sizes in `code.json` (for import into a disassembler).

Repack (`nds_fs::Repacker`) writes files back into an image. Unmodified files are
reproduced byte for byte; a modified file stays in place when it fits its slot
(its extent plus following padding) and is otherwise appended, 512-byte aligned,
after the last allocated byte. See the `nds_fs::repack` module docs for the full
policy.

No ROM images are included or distributed. Bring your own dumps.

## Building

Rust 1.94.1 (pinned via `rust-toolchain.toml`). Requires formatkit 0.1.9 (tagged codecs); until it
is on crates.io, point Cargo at a local checkout with a `[patch.crates-io]` entry in a local,
untracked `.cargo/config.toml`.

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
