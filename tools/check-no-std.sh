#!/usr/bin/env bash
# Per-crate feature check for the no_std library crates.
#
# Every library crate except the `ndskit` facade is `no_std` + `alloc`, with `std`
# (host files, process-wide engine registries, Vorbis decoding) behind its default
# `std` feature. This checks each crate on its own, so no other workspace member's
# features leak in:
#
#   1. `cargo clippy -p <crate> --no-default-features -- -D warnings`
#   2. `cargo clippy -p <crate> -- -D warnings` (default features)
#   3. for crates whose whole dependency graph is no_std, a bare-metal
#      `cargo check --target thumbv7em-none-eabi --no-default-features`
#      (needs `rustup target add thumbv7em-none-eabi`; skipped with a notice if absent)
#
# The other crates build on formatkit, which links `std` today, so they can only be
# checked without their own `std` feature on the host target.
#
# usage: tools/check-no-std.sh [crate...]

set -euo pipefail
cd "$(dirname "$0")/.."

# Library crates whose dependency graph has no std-only crate.
BARE_METAL=(nds-catalog ndskit-patches nds-nitro nds-sad nds-lzma nds-slot2 nds-ircard nds-wireless)
BARE_TARGET=thumbv7em-none-eabi

if (($# > 0)); then
    crates=("$@")
else
    mapfile -t crates < <(for d in crates/*/src/lib.rs; do
        c=${d#crates/}
        c=${c%%/*}
        [[ $c == ndskit ]] || echo "$c"
    done)
fi

fail=0
for c in "${crates[@]}"; do
    if ! grep -q 'no_std' "crates/$c/src/lib.rs"; then
        echo "FAIL $c: lib.rs does not declare no_std" >&2
        fail=1
        continue
    fi
    ok=1
    if ! cargo clippy -q -p "$c" --no-default-features -- -D warnings; then
        echo "FAIL $c: --no-default-features" >&2
        ok=0
    fi
    if ! cargo clippy -q -p "$c" -- -D warnings; then
        echo "FAIL $c: default features" >&2
        ok=0
    fi
    if ((ok)); then
        echo "ok   $c"
    else
        fail=1
    fi
done

if rustup target list --installed 2>/dev/null | grep -qx "$BARE_TARGET"; then
    for c in "${BARE_METAL[@]}"; do
        if cargo check -q -p "$c" --no-default-features --target "$BARE_TARGET"; then
            echo "ok   $c ($BARE_TARGET)"
        else
            echo "FAIL $c: $BARE_TARGET" >&2
            fail=1
        fi
    done
else
    echo "note: $BARE_TARGET not installed; bare-metal checks skipped" >&2
fi

exit $fail
