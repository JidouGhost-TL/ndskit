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
| `ndskit` | Facade re-exporting the format crates |
| `ndskit-cli` | `ndskit` command-line tool |

## Usage

```sh
cargo run -p ndskit-cli -- info game.nds
```

No ROM images are included or distributed. Bring your own dumps.

## Building

Rust 1.94.1 (pinned via `rust-toolchain.toml`).

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

## License

MIT OR Apache-2.0.
