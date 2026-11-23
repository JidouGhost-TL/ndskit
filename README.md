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
| `ndskit` | Facade re-exporting the format crates |
| `ndskit-cli` | `ndskit` command-line tool |

## Usage

```sh
cargo run -p ndskit-cli -- info game.nds
cargo run -p ndskit-cli -- ls game.nds            # name tree with sizes, overlays marked
cargo run -p ndskit-cli -- ls game.nds --flat     # id/kind/start/end/size/path, tab-separated
cargo run -p ndskit-cli -- extract game.nds out/  # out/files/..., out/overlay9/, out/overlay7/
cargo run -p ndskit-cli -- extract game.nds out/ /data/sub   # one file or directory
```

Repack (`nds_fs::Repacker`) writes files back into an image. Unmodified files are
reproduced byte for byte; a modified file stays in place when it fits its slot
(its extent plus following padding) and is otherwise appended, 512-byte aligned,
after the last allocated byte. See the `nds_fs::repack` module docs for the full
policy.

No ROM images are included or distributed. Bring your own dumps.

## Building

Rust 1.94.1 (pinned via `rust-toolchain.toml`).

```sh
cargo test
cargo clippy --all-targets -- -D warnings
NDSKIT_SAMPLES=/path/to/dumps cargo test --release   # optional sweep over your own dumps
```

## License

MIT OR Apache-2.0.
