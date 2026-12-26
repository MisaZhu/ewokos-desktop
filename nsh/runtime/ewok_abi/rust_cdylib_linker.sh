#!/bin/sh
# Minimal linker wrapper for `cargo build --target aarch64-unknown-linux-musl`
# when compiling a `staticlib` whose dependency tree contains an unused cdylib
# (e.g., `oxc_sourcemap`). Strips `-lgcc_s` and `-lc` so `rust-lld` can emit
# the unused `.so` without a Linux sysroot; the real EwokOS ELF link is done
# separately by `aarch64-none-elf-ld` against EwokOS's native libraries.
set -eu
SYSROOT="$(rustc --print sysroot)"
HOST_TRIPLE="$(rustc -vV | sed -n 's/^host: //p')"
RUST_LLD="$SYSROOT/lib/rustlib/$HOST_TRIPLE/bin/rust-lld"
if [ ! -x "$RUST_LLD" ]; then
    RUST_LLD="$(command -v rust-lld 2>/dev/null || command -v ld.lld 2>/dev/null || true)"
fi
if [ -z "$RUST_LLD" ] || [ ! -x "$RUST_LLD" ]; then
    echo "error: rust-lld / ld.lld not found under $SYSROOT/lib/rustlib/$HOST_TRIPLE/bin or PATH" >&2
    exit 1
fi
export DYLD_LIBRARY_PATH="$SYSROOT/lib:${DYLD_LIBRARY_PATH:-}"
export LD_LIBRARY_PATH="$SYSROOT/lib:${LD_LIBRARY_PATH:-}"

n=$#
i=0
while [ "$i" -lt "$n" ]; do
    a="$1"
    shift
    i=$((i + 1))
    case "$a" in
        -lgcc_s|-lc|-Bdynamic) ;;
        *) set -- "$@" "$a" ;;
    esac
done
exec "$RUST_LLD" "$@"
