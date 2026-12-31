#!/bin/sh
# Build the unified native Linux (Unkernel / musl) NSH runtime static ELF:
#   build/linux/aarch64/nsh (default)
#
# Pipeline:
#   1. Cross-compile `nsh-ewokos-runtime` natively for `aarch64-unknown-linux-musl`
#      using `zig cc -target aarch64-linux-musl` for C crates (QuickJS, etc.) into
#      an isolated `CARGO_TARGET_DIR=target/linux-musl` so EwokOS's `target/`
#      cache is never invalidated.
#   2. Compile `nsh/runtime/os_abi/desk_bridge_common.c` + `os_abi/posix/*.c`
#      against `libprotocol.a`, `libplatform.a`, `libdesk.a`, `libdui.a`.
#   3. Link a single self-contained static ARM64 Linux ELF binary (`/bin/nsh`)
#      with zero runtime shared-library dependencies (runs on Unkernel, Alpine,
#      Debian, Android, QEMU Linux).
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

LINUX_ARCH="${BOARD_ARCH:-aarch64}"
case "$LINUX_ARCH" in
    aarch64|arm64)
        RUST_TARGET="aarch64-unknown-linux-musl"
        ZIG_TARGET="aarch64-linux-musl"
        OUT_ARCH="aarch64"
        ;;
    x86_64|amd64)
        RUST_TARGET="x86_64-unknown-linux-musl"
        ZIG_TARGET="x86_64-linux-musl"
        OUT_ARCH="x86_64"
        ;;
    *)
        echo "error: unsupported LINUX_ARCH '$LINUX_ARCH' (supported: aarch64, x86_64)" >&2
        exit 1
        ;;
esac

ZIG_BIN="${ZIG:-$(command -v zig 2>/dev/null || true)}"
if [ -z "$ZIG_BIN" ] || [ ! -x "$ZIG_BIN" ]; then
    for cand in /opt/homebrew/bin/zig /usr/local/bin/zig; do
        if [ -x "$cand" ]; then ZIG_BIN="$cand"; break; fi
    done
fi
if [ -z "$ZIG_BIN" ] || [ ! -x "$ZIG_BIN" ]; then
    echo "error: zig not found (needed for static $ZIG_TARGET cross-compilation)" >&2
    exit 1
fi

OUT_DIR="${LINUX_OUT:-$ROOT/build/linux/$OUT_ARCH}"
OBJ_DIR="$OUT_DIR/obj/nsh/runtime/os_abi"
WRAP_DIR="$OUT_DIR/toolchain-wrappers"
mkdir -p "$OBJ_DIR" "$WRAP_DIR"

# Create tiny CC / AR wrappers for Rust `cc` crate + bindgen.
# Note: `cc-rs` passes 4-part `--target=aarch64-unknown-linux-musl`, which `zig cc`
# rejects in favor of its 3-part `-target aarch64-linux-musl`; strip incoming
# `--target=*` flags in the wrapper.
ZIG_CC_WRAP="$WRAP_DIR/zig-cc-$ZIG_TARGET.sh"
ZIG_AR_WRAP="$WRAP_DIR/zig-ar.sh"
cat > "$ZIG_CC_WRAP" <<EOF
#!/bin/sh
args=""
skip=0
for a in "\$@"; do
    if [ "\$skip" = "1" ]; then
        skip=0
        continue
    fi
    case "\$a" in
        --target=*) continue ;;
        -target) skip=1; continue ;;
    esac
    set -- "\$@"
done
exec /usr/bin/env python3 -c '
import os, sys
zig, tgt = sys.argv[1], sys.argv[2]
out = [zig, "cc", "-target", tgt]
it = iter(sys.argv[3:])
for a in it:
    if a.startswith("--target="): continue
    if a == "-target":
        next(it, None)
        continue
    out.append(a)
os.execv(zig, out)
' "$ZIG_BIN" "$ZIG_TARGET" "\$@"
EOF
cat > "$ZIG_AR_WRAP" <<EOF
#!/bin/sh
exec "$ZIG_BIN" ar "\$@"
EOF
chmod +x "$ZIG_CC_WRAP" "$ZIG_AR_WRAP"

FEATURES="${NSH_RUNTIME_FEATURES:-${NSH_FEATURES:-profile-slim}}"
CARGO_TARGET_DIR_LINUX="$ROOT/target/linux-musl"
RUST_LIB="$CARGO_TARGET_DIR_LINUX/$RUST_TARGET/release/libnsh_ewokos_runtime.a"
NSH_BIN="$OUT_DIR/nsh"
FEATURES_STAMP="$OUT_DIR/.nsh-features"

prev_features=""
if [ -f "$FEATURES_STAMP" ]; then
    prev_features="$(cat "$FEATURES_STAMP" 2>/dev/null || true)"
fi
if [ "$prev_features" != "$FEATURES" ]; then
    FORCE_NSH=1
fi

RUST_TARGET_ENV="$(printf '%s' "$RUST_TARGET" | tr '-' '_')"

ZIG_LIB_DIR="$("$ZIG_BIN" env | sed -n 's/.*\.lib_dir = "\(.*\)",/\1/p')"
BINDGEN_MUSL_ARGS="--target=$RUST_TARGET -isystem $ZIG_LIB_DIR/libc/include/${OUT_ARCH}-linux-musl -isystem $ZIG_LIB_DIR/libc/include/generic-musl -isystem $ZIG_LIB_DIR/libc/include/${OUT_ARCH}-linux-any -isystem $ZIG_LIB_DIR/libc/include/any-linux-any"

echo "[nsh-linux] cargo build --release --target $RUST_TARGET (features: $FEATURES)"
# Exported: dash does not pass assignments placed before `eval` to the command.
export CARGO_TARGET_DIR="$CARGO_TARGET_DIR_LINUX"
export BINDGEN_EXTRA_CLANG_ARGS="$BINDGEN_MUSL_ARGS"
eval "CC_${RUST_TARGET_ENV}=\"$ZIG_CC_WRAP\" \
AR_${RUST_TARGET_ENV}=\"$ZIG_AR_WRAP\" \
CFLAGS_${RUST_TARGET_ENV}=\"-O2\" \
RUSTFLAGS=\"-C panic=abort -C target-feature=+crt-static\" \
cargo build --release --target \"$RUST_TARGET\" -p nsh-ewokos-runtime --lib --no-default-features --features \"$FEATURES\""

# Ensure core static libraries exist (build them directly if invoked standalone).
if [ ! -f "$OUT_DIR/libdesk.a" ] || [ ! -f "$OUT_DIR/libdui.a" ] || [ ! -f "$OUT_DIR/libplatform.a" ]; then
    echo "[nsh-linux] compiling libprotocol/libplatform/libdesk/libdui for $ZIG_TARGET"
    LIB_OBJ="$OUT_DIR/obj/libs"
    mkdir -p "$LIB_OBJ"
    CINC="-I$ROOT/libs/protocol/include -I$ROOT/libs/protocol/include/desk -I$ROOT/libs/platform/include -I$ROOT/libs/libdesk/include -I$ROOT/libs/libdui/include"
    CFLAGS_LIB="-std=gnu11 -O2 -Wall -Wextra -Wno-unused-parameter -Wno-sign-compare $CINC"

    PROTO_OBJS=""
    for src in "$ROOT"/libs/protocol/src/*.c; do
        obj="$LIB_OBJ/proto_$(basename "$src" .c).o"
        "$ZIG_BIN" cc -target "$ZIG_TARGET" $CFLAGS_LIB -c "$src" -o "$obj"
        PROTO_OBJS="$PROTO_OBJS $obj"
    done
    "$ZIG_BIN" ar rcs "$OUT_DIR/libprotocol.a" $PROTO_OBJS

    PLAT_OBJS=""
    for src in "$ROOT"/libs/platform/src/posix/*.c; do
        obj="$LIB_OBJ/plat_$(basename "$src" .c).o"
        "$ZIG_BIN" cc -target "$ZIG_TARGET" $CFLAGS_LIB -c "$src" -o "$obj"
        PLAT_OBJS="$PLAT_OBJS $obj"
    done
    "$ZIG_BIN" ar rcs "$OUT_DIR/libplatform.a" $PLAT_OBJS

    DESK_OBJS=""
    for src in "$ROOT"/libs/libdesk/src/*.c "$ROOT"/libs/libdesk/src/posix/*.c; do
        obj="$LIB_OBJ/desk_$(basename "$src" .c).o"
        "$ZIG_BIN" cc -target "$ZIG_TARGET" $CFLAGS_LIB -c "$src" -o "$obj"
        DESK_OBJS="$DESK_OBJS $obj"
    done
    "$ZIG_BIN" ar rcs "$OUT_DIR/libdesk.a" $DESK_OBJS

    DUI_OBJS=""
    for src in "$ROOT"/libs/libdui/src/*.c "$ROOT"/libs/libdui/src/posix/*.c; do
        obj="$LIB_OBJ/dui_$(basename "$src" .c).o"
        "$ZIG_BIN" cc -target "$ZIG_TARGET" $CFLAGS_LIB -c "$src" -o "$obj"
        DUI_OBJS="$DUI_OBJS $obj"
    done
    "$ZIG_BIN" ar rcs "$OUT_DIR/libdui.a" $DUI_OBJS
fi

echo "[nsh-linux] compiling nsh/runtime/os_abi/{desk_bridge_common,posix/*}.c"
CINC="-I$ROOT/libs/protocol/include -I$ROOT/libs/protocol/include/desk -I$ROOT/libs/platform/include -I$ROOT/libs/libdesk/include -I$ROOT/libs/libdui/include"
ABI_OBJS=""
for src in \
    "$ROOT/nsh/runtime/os_abi/desk_bridge_common.c" \
    "$ROOT/nsh/runtime/os_abi/posix/main_entry_posix.c" \
    "$ROOT/nsh/runtime/os_abi/posix/os_bridge_posix.c" \
    "$ROOT/nsh/runtime/os_abi/posix/term_bridge_posix.c"; do
    obj="$OBJ_DIR/$(basename "$src" .c).o"
    "$ZIG_BIN" cc -target "$ZIG_TARGET" -std=gnu11 -O2 -Wall -Wextra \
        -Wno-unused-parameter -Wno-sign-compare $CINC -c "$src" -o "$obj"
    ABI_OBJS="$ABI_OBJS $obj"
done

RUST_SYSROOT="$(rustc --print sysroot)"
RUST_UNWIND="$RUST_SYSROOT/lib/rustlib/$RUST_TARGET/lib/self-contained/libunwind.a"

echo "[nsh-linux] linking static $NSH_BIN"
"$ZIG_BIN" cc -target "$ZIG_TARGET" -static -O2 -Wl,--gc-sections -Wl,--strip-debug \
    $ABI_OBJS \
    "$RUST_LIB" \
    "$OUT_DIR/libdesk.a" \
    "$OUT_DIR/libdui.a" \
    "$OUT_DIR/libplatform.a" \
    "$OUT_DIR/libprotocol.a" \
    "$RUST_UNWIND" \
    -lpthread -lm \
    -o "$NSH_BIN"

chmod +x "$NSH_BIN"
printf '%s\n' "$FEATURES" > "$FEATURES_STAMP"
file "$NSH_BIN"
ls -lh "$NSH_BIN"
