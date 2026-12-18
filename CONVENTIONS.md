# ndskit conventions

## Corpus tests

Real-data validation runs against a caller-managed corpus directory outside the
repository. The repository holds the tests; the corpus holds the samples and
their golden digests.

- **Never invoke a real-corpus suite with `cargo test` directly.** Use
  `tools/run-corpus-safe.sh` with `FORMATKIT_CORPUS_DIR` set. The wrapper holds
  a per-user cross-worktree lock, forces one Cargo job and one Rust test
  thread, lowers CPU/I/O priority, applies a hard timeout, and kills the entire
  process group if its terminal or tool session is interrupted. The harness
  refuses a configured corpus outside the wrapper.
- The shared harness (`formatkit-corpus-test`) reads `FORMATKIT_CORPUS_DIR`,
  `FORMATKIT_CORPUS_REQUIRED`, `FORMATKIT_CORPUS_WRITE` and
  `FORMATKIT_CORPUS_MANIFEST_SHA256`. Tests use only these names; no crate
  defines its own sample variable. Unset `FORMATKIT_CORPUS_DIR` → every corpus
  test skips, so a fresh clone and CI never need a corpus.
- One mechanism. Each corpus subdirectory is self-describing: a `spec.json` in
  `$FORMATKIT_CORPUS_DIR/<key>/` lists its sample files and each file's
  expected golden digest. A crate implements `formatkit_corpus_test::Digest`
  for one view of its format and calls
  `formatkit_corpus_test::run_dir("<key>", &Subject)`; the runner reads the
  spec, digests each listed sample, and deep-compares to `expect`.
- Keys name a format or a view of one, never a source: `nitro-nclr`,
  `nitro-bg-render`, `snd-swar`, `tagged-lz10`, `rom-filesystem`. One handler
  per subdirectory: a key maps to exactly one `Digest`. A test that needs a
  different view of the same bytes uses its own key.
- The digest is canonical, deterministic JSON: parsed fields, `roundtrip_ok`
  where a format round-trips, and content hashes
  (`formatkit_corpus_test::hash_bytes`) of decoded output — pixels, PCM, MIDI
  bytes, decompressed payloads. Thresholds and cross-file references collapse
  into exact golden equality; there are no ad-hoc asserts.
- Every digest carries a sorted, non-empty `coverage` array of format-behaviour
  atoms: variants, flags, bit depth, mapping mode, codec, framing quirks,
  `roundtrip:differs`. Atoms describe the bytes, never where they came from.
- Decode parameters a file cannot carry itself (dimensions, a partner file, a
  documented reference value to check against) come from the spec entry's
  `args`, read via `Args`. Multi-file subjects name their companions in
  `args.curation_files` and read each companion by its role name in `args`.
- A digest returns an error for input outside its view; it never panics. In
  write mode an error moves a candidate into the spec's `excluded` map with the
  error as its reason.
- The Rust test names no sample files and no sources; filenames live only in
  `spec.json`. Tracked code, tests, docs and commit messages name no game,
  title, product code or local path, and quote no population counts.
- `FORMATKIT_CORPUS_WRITE=1` **enrolls as well as regenerates**: it creates a
  missing `spec.json` and adds any sample the spec does not list. A file
  already listed is a **contract** — a digest failure there stays fatal even
  under write. A file not yet listed is a **candidate**: if it does not digest,
  it lands in `excluded` with the error. Review that map.
- Read mode requires every file present to be in `samples` or `excluded`;
  required mode fails on a file in neither.
- `spec.json`, `manifest.json` and `versions.json` are harness bookkeeping, per
  `formatkit_corpus::is_sample_name`.

### Building a corpus

1. **Survey.** Gather candidates for one key into a disposable staging
   directory `<staging>/<survey>/<key>/` and run
   `FORMATKIT_CORPUS_DIR=<staging>/<survey> FORMATKIT_CORPUS_WRITE=1 tools/run-corpus-safe.sh -p <crate> --test corpus`.
   Multi-file candidates need their `args` written into a skeleton
   `spec.json` first.
2. **Curate.**
   `python3 tools/curate-corpus.py <staging>/<survey>/<key> --output <candidates>/<key> --report <reports>/<key>.json`
   exact-deduplicates the survey and selects a deterministic, byte-efficient
   subset preserving the complete coverage-atom union plus the smallest and
   largest sample. `--no-boundaries` drops the size boundaries for a key where
   size does not select behaviour. The curator refuses a non-empty destination.
3. **Promote.** Validate the candidate directory in required mode, then move it
   under the promoted corpus root.
4. **Verify.**
   `FORMATKIT_CORPUS_REQUIRED=1 tools/run-corpus-safe.sh -p <crate> --test corpus`
   re-digests every enrolled file.

## Corpus tests must not pass vacuously

- `FORMATKIT_CORPUS_REQUIRED=1` turns "no corpus" from a skip into a failure,
  and a key that inspected no samples into a failure. Its guard lives inside
  `run_dir`, so a test that walks the corpus itself must route through
  `formatkit_corpus_test::corpus_root(what)`, never `formatkit_corpus::dir()`.
  Sidecar reads in multi-file digests go through `corpus_root` too.
- Sample floors are per key, not aggregate: each key has its own test, so one
  format's samples vanishing fails that test even when the rest stay green.

## What a round-trip test does and does not prove

A byte-identical rewrite of a container that keeps its skeleton and splices
member bodies back in also succeeds when the parser mislocated its members —
it puts the wrong bytes in the wrong holes and lands on the original. Any error
symmetric between parse and emit cancels.

Read `roundtrip_ok` as "we can rewrite this file without damaging it", not as
"we understood this format". The digests add teeth by hashing *decoded*
output — rendered pixels, decoded PCM, exported MIDI, decompressed payloads —
which a symmetric framing error does not reproduce, and repack checks that
grow one member and demand every other member stays unchanged.

## Command line

The `ndskit` binary follows the GameTL canonical kit CLI standard.

- **Thin CLI.** `ndskit-cli` parses arguments (clap v4 derive), calls one library
  operation, renders its `ndskit::Report` (human text, JSON, or JSONL rows) and maps
  failures to exit codes. Parsing, decoding, verification and file layout live in the
  library crates and the `ndskit` facade's operation modules, never in the CLI crate.
- **Grammar.** `ndskit <verb>` for the universal queries `info`, `detect`,
  `capabilities`; `ndskit <noun> <verb>` for domain operations: `archive` (`list`,
  `extract`), `assets` (`export`), `save` (`info`, `verify`, `get`, `set`, `fix`), `text`
  (`extract`, `glyphs`, `replace`), `patch` (`apply`, `create`), `code` (`unpack`,
  `overlay`), `audio`/`gfx`/`video` (`info`, `export`), and the console noun `rom`
  (`info`, `static`, `unpack`, `pack`, `rebuild`, `trim`) for cartridge-image concepts.
  A universal concept goes under its universal noun.
- **Flags.** `-o/--output`, `--json`, `--jsonl`, `--format` (data formats only, never
  output rendering), `--force`, `--verify`, `-j/--jobs`, `-q/--quiet`, `-V/--version` keep
  the same names and meaning on every command. A command that writes refuses an existing
  output file or non-empty output directory without `--force` (exit 2).
- **Contracts.** `--version --json` prints `formatkit.build-identity.v1`;
  `capabilities --json` prints `formatkit.capabilities.v1`. Exit codes are `0`, `1`
  (runtime, format or verification failure), `2` (usage or refused overwrite), `130`
  (interrupted). With `--json`/`--jsonl` a failure prints one
  `{"ok": false, "error": {"code", "message", "exit_code"}}` object on stderr.
- **Capabilities are code.** Each format crate's `catalog::FORMATS` records what it
  supports for each format it owns and the highest verified tier; claim a capability only
  with a public API and a test behind it, and tier 2 only for formats whose listed corpus
  keys pass in required mode. Regenerate `CAPABILITIES.md` and `capabilities.json` with
  `NDSKIT_BLESS=1 cargo test -p ndskit-cli --test capabilities`.
- **Compatibility.** The pre-standard spellings stay as hidden commands with their
  original arguments and output (scripts depend on them); new behaviour goes only into
  the standard grammar.
- **Hooks.** `git config core.hooksPath .githooks` enables the pre-commit privacy gates
  (clean-room scan of the index snapshot, private-path scan); they need a gametl
  checkout (`GAMETL_DIR`).

## no_std library crates

Every library crate starts with `#![cfg_attr(not(feature = "std"), no_std)]` and
`extern crate alloc;`, and has `default = ["std"]`. The `ndskit` facade declares the same
attribute: without `std` it is the format-crate re-exports alone, and every operation module
is behind `std`. `ndskit-cli` stays `std`.

- Each module file imports `use crate::prelude::*;` (`Vec`, `String`, `Box`, `ToString`,
  `ToOwned`, `format!`, `vec!`; `HashMap`/`HashSet` where the crate uses them, which are
  `BTreeMap`/`BTreeSet` without `std`). Use `core::`/`alloc::` paths, not `std::`, outside
  `std`-only code.
- Host I/O (`std::fs`, `std::path`, `std::io`), process-wide registries
  (`std::sync::OnceLock`) and `std`-only dependencies go behind `#[cfg(feature = "std")]`;
  the default build's API and behaviour are the same as before.
- A crate's `std` feature enables `std` on the ndskit crates it depends on; workspace
  dependencies on ndskit crates are `default-features = false`, and the facade, the CLI
  and dev-dependencies turn `std` on.
- formatkit dependencies are `default-features = false` in the workspace; a crate's `std`
  feature turns on `std` for each formatkit crate it uses (and `formatkit-codec/lzma`,
  which needs `std`). Code that only exists with formatkit's `std` (for example LZMA
  decoding) is behind `#[cfg(feature = "std")]`.
- Floating-point methods (`sqrt`, `floor`, `sin`, ...) come from `std`. Without `std` a
  crate's private `float` module implements the ones it uses through `libm`, and the
  prelude brings that trait into scope, so call sites stay `x.sqrt()`; with `std` the
  module is empty and the inherent methods are used.
- `tools/check-no-std.sh` runs clippy on each crate with and without default features
  and checks every library crate on `thumbv7em-none-eabi`.
- The standalone synth crates the facade takes by path, `nitro-sequencer`
  (`../nitro-sequencer-rs`, the NitroSDK SND sequencer) and the `nds-spu` hardware model it
  builds on (`../nds-spu-rs`), follow the same rules in their own repositories and check
  there, including on `thumbv7em-none-eabi`.
