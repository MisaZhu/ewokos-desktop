#!/bin/sh
# Build a standalone native Rust application (appType: "rust") with ZERO NSH
# dependency for EwokOS (AArch64), Unkernel / Linux (static musl ELF), or host.
#
# Supports both:
#   --mode service  Pure CLI / background daemon (links only ewok-rust-abi + libc/libsocket)
#   --mode gui      Self-drawn native desktop GUI (adds ewok-desk + libdesk/libplatform)
#
# Usage:
#   ./scripts/build-rust-app.sh --package <crate> --out <bin> \
#       [--lib <staticlib_stem>] [--mode service|gui] \
#       [--target ewokos|linux|host] [--arch aarch64|x86_64] \
#       [--manifest-path <path/to/Cargo.toml>] [--features <f1,f2>]
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
RUST_ABI_DIR="$ROOT/libs/ewok-rust-abi"

PKG=""
LIB_NAME=""
OUT_BIN=""
MODE="service"
TARGET="ewokos"
ARCH="${BOARD_ARCH:-aarch64}"
MANIFEST=""
FEATURES=""

usage() {
    cat >&2 <<EOF
Usage: $0 --package <crate> --out <output-binary> [options]

Options:
  --package <crate>       Cargo package name (required)
  --lib <stem>            Rust staticlib name (default: <package> with '-' -> '_')
  --out <path>            Output executable path (required)
  --mode service|gui|sokol|nsh-ui|zygote|ui-plugin
                          Build mode:
                            service   CLI / background daemon
                            gui       Self-drawn native GUI (ewok-desk)
                            sokol     Native 3D GUI (ewok-sokol + ewok-desk + libx fallback)
                            nsh-ui    Standalone pure-Rust NSH UI ELF
                            zygote    Shared COW Rust UI host (/bin/rust-zygote + libdl)
                            ui-plugin Ultra-thin #![no_std] .so UI plugin (~20-50 KB)
  --target ewokos|linux|host
                          Target OS: native EwokOS ELF, Unkernel/Linux static musl ELF, or host (default: ewokos)
  --arch aarch64|x86_64   CPU architecture for --target linux (default: aarch64)
  --manifest-path <path>  Optional Cargo.toml for external out-of-tree Rust apps
  --features <list>       Optional comma-separated Cargo features
EOF
    exit 2
}

while [ $# -gt 0 ]; do
    case "$1" in
        --package|-p)       PKG="$2"; shift 2 ;;
        --lib)              LIB_NAME="$2"; shift 2 ;;
        --out|-o)           OUT_BIN="$2"; shift 2 ;;
        --mode)             MODE="$2"; shift 2 ;;
        --target)           TARGET="$2"; shift 2 ;;
        --arch)             ARCH="$2"; shift 2 ;;
        --manifest-path)    MANIFEST="$2"; shift 2 ;;
        --features)         FEATURES="$2"; shift 2 ;;
        -h|--help)          usage ;;
        *) echo "error: unknown option '$1'" >&2; usage ;;
    esac
done

[ -n "$PKG" ] || usage
[ -n "$OUT_BIN" ] || usage
[ -n "$LIB_NAME" ] || LIB_NAME="$(printf '%s' "$PKG" | tr '-' '_')"

case "$MODE" in
    service|gui|sokol|nsh-ui|zygote|ui-plugin) ;;
    *) echo "error: invalid --mode '$MODE' (expected: service|gui|sokol|nsh-ui|zygote|ui-plugin)" >&2; exit 2 ;;
esac

mkdir -p "$(dirname "$OUT_BIN")"
OUT_ABS="$(cd "$(dirname "$OUT_BIN")" && pwd)/$(basename "$OUT_BIN")"

CARGO_EXTRA=""
if [ -n "$MANIFEST" ]; then
    CARGO_EXTRA="--manifest-path $MANIFEST"
fi
if [ -n "$FEATURES" ]; then
    CARGO_EXTRA="$CARGO_EXTRA --features $FEATURES"
fi

# ---------------------------------------------------------------------------
# Host build (macOS / Linux local run)
# ---------------------------------------------------------------------------
if [ "$TARGET" = "host" ]; then
    if [ "$MODE" = "ui-plugin" ]; then
        echo "[rust-app:host:ui-plugin] cargo build --profile release-small -p $PKG --lib"
        # shellcheck disable=SC2086
        cargo build --profile release-small -p "$PKG" --lib $CARGO_EXTRA
        HOST_DIR="$ROOT/target/release-small"
        if [ -n "$MANIFEST" ]; then
            HOST_DIR="$(cd "$(dirname "$MANIFEST")" && pwd)/target/release-small"
        fi
        if [ -f "$HOST_DIR/lib${LIB_NAME}.dylib" ]; then
            cp "$HOST_DIR/lib${LIB_NAME}.dylib" "$OUT_ABS"
        else
            cp "$HOST_DIR/lib${LIB_NAME}.so" "$OUT_ABS"
        fi
        ls -lh "$OUT_ABS"
        exit 0
    fi
    echo "[rust-app:host] cargo build --release -p $PKG --bin $PKG"
    # shellcheck disable=SC2086
    cargo build --release -p "$PKG" --bin "$PKG" $CARGO_EXTRA
    HOST_DIR="$ROOT/target/release"
    if [ -n "$MANIFEST" ]; then
        HOST_DIR="$(cd "$(dirname "$MANIFEST")" && pwd)/target/release"
    fi
    cp "$HOST_DIR/$PKG" "$OUT_ABS"
    ls -lh "$OUT_ABS"
    exit 0
fi

# ---------------------------------------------------------------------------
# Unkernel / Linux static musl ELF build (zero shared-library dependencies)
# ---------------------------------------------------------------------------
if [ "$TARGET" = "linux" ]; then
    case "$ARCH" in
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
        *) echo "error: unsupported --arch '$ARCH'" >&2; exit 2 ;;
    esac

    ZIG_BIN="${ZIG:-$(command -v zig 2>/dev/null || true)}"
    if [ -z "$ZIG_BIN" ] || [ ! -x "$ZIG_BIN" ]; then
        for cand in /opt/homebrew/bin/zig /usr/local/bin/zig; do
            if [ -x "$cand" ]; then ZIG_BIN="$cand"; break; fi
        done
    fi
    if [ -z "$ZIG_BIN" ] || [ ! -x "$ZIG_BIN" ]; then
        echo "error: zig not found (needed for static $ZIG_TARGET cross-link)" >&2
        exit 1
    fi

    LINUX_OUT="${LINUX_OUT:-$ROOT/build/linux/$OUT_ARCH}"
    OBJ_DIR="$LINUX_OUT/obj/rust-apps/$PKG"
    WRAP_DIR="$LINUX_OUT/toolchain-wrappers"
    mkdir -p "$OBJ_DIR" "$WRAP_DIR"

    ZIG_CC_WRAP="$WRAP_DIR/zig-cc-$ZIG_TARGET.sh"
    ZIG_AR_WRAP="$WRAP_DIR/zig-ar.sh"
    if [ ! -x "$ZIG_CC_WRAP" ]; then
        cat > "$ZIG_CC_WRAP" <<EOF
#!/bin/sh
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
        chmod +x "$ZIG_CC_WRAP"
    fi
    if [ ! -x "$ZIG_AR_WRAP" ]; then
        cat > "$ZIG_AR_WRAP" <<EOF
#!/bin/sh
exec "$ZIG_BIN" ar "\$@"
EOF
        chmod +x "$ZIG_AR_WRAP"
    fi

    RUST_TARGET_ENV="$(printf '%s' "$RUST_TARGET" | tr '-' '_')"
    USE_SOKOL_GPU=0
    if [ "$MODE" = "sokol" ] && [ "${SOKOL_GPU:-0}" = "1" ]; then
        USE_SOKOL_GPU=1
    fi
    if [ "$USE_SOKOL_GPU" = "1" ]; then
        CARGO_TARGET_DIR_LINUX="${CARGO_TARGET_DIR:-$ROOT/target/linux-musl-gpu}"
        RUST_CRT_FLAG="-C target-feature=-crt-static"
    else
        CARGO_TARGET_DIR_LINUX="${CARGO_TARGET_DIR:-$ROOT/target/linux-musl}"
        RUST_CRT_FLAG="-C target-feature=+crt-static"
    fi
    export CARGO_TARGET_DIR="$CARGO_TARGET_DIR_LINUX"
    export EWOK_DESK_EXTERNAL_LINK=1
    export EWOK_SOKOL_EXTERNAL_LINK=1

    echo "[rust-app:linux:$MODE] cargo build --release --target $RUST_TARGET -p $PKG --lib (SOKOL_GPU=$USE_SOKOL_GPU)"
    # shellcheck disable=SC2086
    eval "CC_${RUST_TARGET_ENV}=\"$ZIG_CC_WRAP\" \
        AR_${RUST_TARGET_ENV}=\"$ZIG_AR_WRAP\" \
        CFLAGS_${RUST_TARGET_ENV}=\"-O2\" \
        RUSTFLAGS=\"-C panic=abort $RUST_CRT_FLAG\" \
        cargo build --release --target \"$RUST_TARGET\" -p \"$PKG\" --lib $CARGO_EXTRA"

    RUST_LIB="$CARGO_TARGET_DIR_LINUX/$RUST_TARGET/release/lib${LIB_NAME}.a"
    if [ ! -f "$RUST_LIB" ]; then
        echo "error: expected staticlib at $RUST_LIB" >&2
        exit 1
    fi

    "$ZIG_BIN" cc -target "$ZIG_TARGET" -std=gnu11 -O2 -Wall -Wextra \
        -c "$RUST_ABI_DIR/rust_main_entry.c" \
        -o "$OBJ_DIR/rust_main_entry.o"

    EXTRA_LINK=""
    if [ "$MODE" = "gui" ] || [ "$MODE" = "sokol" ] || [ "$MODE" = "nsh-ui" ]; then
        CINC="-I$ROOT/libs/protocol/include -I$ROOT/libs/protocol/include/desk -I$ROOT/libs/platform/include -I$ROOT/libs/libdesk/include -I$ROOT/libs/libdui/include"
        if [ ! -f "$LINUX_OUT/libdesk.a" ] || [ ! -f "$LINUX_OUT/libplatform.a" ] || [ ! -f "$LINUX_OUT/libprotocol.a" ]; then
            echo "[rust-app:linux:$MODE] building libprotocol/libplatform/libdesk for $ZIG_TARGET"
            LIB_OBJ="$LINUX_OUT/obj/libs"
            mkdir -p "$LIB_OBJ"
            CFLAGS_LIB="-std=gnu11 -O2 -Wall -Wextra -Wno-unused-parameter -Wno-sign-compare $CINC"

            PROTO_OBJS=""
            for src in "$ROOT"/libs/protocol/src/*.c; do
                obj="$LIB_OBJ/proto_$(basename "$src" .c).o"
                # shellcheck disable=SC2086
                "$ZIG_BIN" cc -target "$ZIG_TARGET" $CFLAGS_LIB -c "$src" -o "$obj"
                PROTO_OBJS="$PROTO_OBJS $obj"
            done
            # shellcheck disable=SC2086
            "$ZIG_BIN" ar rcs "$LINUX_OUT/libprotocol.a" $PROTO_OBJS

            PLAT_OBJS=""
            for src in "$ROOT"/libs/platform/src/posix/*.c; do
                obj="$LIB_OBJ/plat_$(basename "$src" .c).o"
                # shellcheck disable=SC2086
                "$ZIG_BIN" cc -target "$ZIG_TARGET" $CFLAGS_LIB -c "$src" -o "$obj"
                PLAT_OBJS="$PLAT_OBJS $obj"
            done
            # shellcheck disable=SC2086
            "$ZIG_BIN" ar rcs "$LINUX_OUT/libplatform.a" $PLAT_OBJS

            DESK_OBJS=""
            for src in "$ROOT"/libs/libdesk/src/*.c "$ROOT"/libs/libdesk/src/posix/*.c; do
                obj="$LIB_OBJ/desk_$(basename "$src" .c).o"
                # shellcheck disable=SC2086
                "$ZIG_BIN" cc -target "$ZIG_TARGET" $CFLAGS_LIB -c "$src" -o "$obj"
                DESK_OBJS="$DESK_OBJS $obj"
            done
            # shellcheck disable=SC2086
            "$ZIG_BIN" ar rcs "$LINUX_OUT/libdesk.a" $DESK_OBJS
        fi

        # shellcheck disable=SC2086
        "$ZIG_BIN" cc -target "$ZIG_TARGET" -std=gnu11 -O2 -Wall -Wextra -Wno-unused-parameter $CINC \
            -c "$ROOT/rust/ewok-desk/csrc/ewok_desk_shim.c" \
            -o "$OBJ_DIR/ewok_desk_shim.o"
        EXTRA_LINK="$OBJ_DIR/ewok_desk_shim.o $LINUX_OUT/libdesk.a $LINUX_OUT/libplatform.a $LINUX_OUT/libprotocol.a"

        if [ "$MODE" = "sokol" ]; then
            if [ "$USE_SOKOL_GPU" = "1" ]; then
                GPU_OUT_DIR="$ROOT/build/sdesk-gpu"
                GPU_LIB="$GPU_OUT_DIR/$RUST_TARGET/release/libsdesk_gpu.a"
                echo "[rust-app:linux:sokol-gpu] building libsdesk_gpu.a for $RUST_TARGET"
                (unset CARGO_TARGET_DIR && cargo build --locked --release \
                    --manifest-path "$ROOT/libs/libsokol/gpu/Cargo.toml" \
                    --target-dir "$GPU_OUT_DIR" \
                    --target "$RUST_TARGET")
                SOKOL_GPU_OBJ="$LINUX_OUT/obj/sokol-gpu"
                mkdir -p "$SOKOL_GPU_OBJ"
                SOKOL_INC="-I$ROOT/libs/libsokol/include -I$ROOT/libs/libsokol/src -I$ROOT/libs/libsokol/third_party/sokol"
                SOKOL_GPU_OBJS=""
                for src in \
                    "$ROOT/libs/libsokol/src/sokol_impl.c" \
                    "$ROOT/libs/libsokol/src/sokol_desk.c" \
                    "$ROOT/libs/libsokol/src/sokol_scene.c" \
                    "$ROOT/libs/libsokol/src/sokol_matrix.c" \
                    "$ROOT/libs/libsokol/src/sokol_world.c" \
                    "$ROOT/libs/libsokol/src/sokol_pass.c" \
                    "$ROOT/libs/libsokol/src/frame_cache.c" \
                    "$ROOT/libs/libsokol/src/backends/backend_sw_neon.c" \
                    "$ROOT/libs/libsokol/src/backends/backend_hw_probes.c" \
                    "$ROOT/libs/libsokol/src/backends/backend_gpu.c" \
                    "$ROOT/rust/ewok-sokol/csrc/ewok_sokol_shim.c"; do
                    obj="$SOKOL_GPU_OBJ/$(basename "$src" .c).o"
                    # shellcheck disable=SC2086
                    "$ZIG_BIN" cc -target "$ZIG_TARGET" -std=gnu11 -O2 -Wall -Wextra \
                        -Wno-unused-parameter -Wno-sign-compare -DSDESK_NATIVE_GPU -DSOKOL_DUMMY_BACKEND \
                        $SOKOL_INC -c "$src" -o "$obj"
                    SOKOL_GPU_OBJS="$SOKOL_GPU_OBJS $obj"
                done
                # shellcheck disable=SC2086
                "$ZIG_BIN" ar rcs "$LINUX_OUT/libsokol-gpu.a" $SOKOL_GPU_OBJS
                EXTRA_LINK="$LINUX_OUT/libsokol-gpu.a $GPU_LIB $EXTRA_LINK"
            else
                if [ ! -f "$LINUX_OUT/libsokol.a" ]; then
                    echo "error: $LINUX_OUT/libsokol.a not found (run 'make $LINUX_OUT/libsokol.a' first)" >&2
                    exit 1
                fi
                # shellcheck disable=SC2086
                "$ZIG_BIN" cc -target "$ZIG_TARGET" -std=gnu11 -O2 -Wall -Wextra -Wno-unused-parameter \
                    -I"$ROOT/libs/libsokol/include" \
                    -c "$ROOT/rust/ewok-sokol/csrc/ewok_sokol_shim.c" \
                    -o "$OBJ_DIR/ewok_sokol_shim.o"
                EXTRA_LINK="$OBJ_DIR/ewok_sokol_shim.o $LINUX_OUT/libsokol.a $EXTRA_LINK"
            fi
        fi

        if [ "$MODE" = "nsh-ui" ]; then
            if [ ! -f "$LINUX_OUT/libdui.a" ]; then
                echo "[rust-app:linux:nsh-ui] building libdui for $ZIG_TARGET"
                LIB_OBJ="$LINUX_OUT/obj/libs"
                mkdir -p "$LIB_OBJ"
                CFLAGS_LIB="-std=gnu11 -O2 -Wall -Wextra -Wno-unused-parameter -Wno-sign-compare $CINC"
                DUI_OBJS=""
                for src in "$ROOT/libs/libdui/src/dui_draw.c" "$ROOT/libs/libdui/src/dui_font.c" "$ROOT/libs/libdui/src/posix/dui_font_posix.c"; do
                    obj="$LIB_OBJ/dui_$(basename "$src" .c).o"
                    # shellcheck disable=SC2086
                    "$ZIG_BIN" cc -target "$ZIG_TARGET" $CFLAGS_LIB -c "$src" -o "$obj"
                    DUI_OBJS="$DUI_OBJS $obj"
                done
                # shellcheck disable=SC2086
                "$ZIG_BIN" ar rcs "$LINUX_OUT/libdui.a" $DUI_OBJS
            fi
            # shellcheck disable=SC2086
            "$ZIG_BIN" cc -target "$ZIG_TARGET" -std=gnu11 -O2 -Wall -Wextra -Wno-unused-parameter $CINC \
                -c "$ROOT/rust/ewok-nsh-ui/csrc/ewok_dui_shim.c" \
                -o "$OBJ_DIR/ewok_dui_shim.o"
            EXTRA_LINK="$OBJ_DIR/ewok_dui_shim.o $LINUX_OUT/libdui.a $EXTRA_LINK"
        fi
    fi

    RUST_SYSROOT="$(rustc --print sysroot)"
    RUST_UNWIND="$RUST_SYSROOT/lib/rustlib/$RUST_TARGET/lib/self-contained/libunwind.a"

    if [ "$USE_SOKOL_GPU" = "1" ]; then
        echo "[rust-app:linux:$MODE] linking dynamic GPU ELF $OUT_ABS"
        # shellcheck disable=SC2086
        "$ZIG_BIN" cc -target "$ZIG_TARGET" -dynamic -O2 -Wl,--gc-sections -Wl,--strip-debug \
            "$OBJ_DIR/rust_main_entry.o" \
            "$RUST_LIB" \
            $EXTRA_LINK \
            -ldl -lunwind -lpthread -lm \
            -o "$OUT_ABS"
    else
        echo "[rust-app:linux:$MODE] linking static ELF $OUT_ABS"
        # shellcheck disable=SC2086
        "$ZIG_BIN" cc -target "$ZIG_TARGET" -static -O2 -Wl,--gc-sections -s \
            "$OBJ_DIR/rust_main_entry.o" \
            "$RUST_LIB" \
            $EXTRA_LINK \
            "$RUST_UNWIND" \
            -lpthread -lm \
            -o "$OUT_ABS"
    fi
    chmod +x "$OUT_ABS"
    ls -lh "$OUT_ABS"
    exit 0
fi

# ---------------------------------------------------------------------------
# Native EwokOS AArch64 ELF build (zero Linux svc, zero NSH)
# ---------------------------------------------------------------------------
if [ "$TARGET" != "ewokos" ]; then
    echo "error: unsupported --target '$TARGET' (expected: ewokos|linux|host)" >&2
    exit 2
fi

if [ -n "${EWOKOS_DIR:-}" ]; then
    EWOKOS_DIR="$EWOKOS_DIR"
elif [ -d "$ROOT/../../system/basic" ] || [ -d "$ROOT/../../kernel" ]; then
    EWOKOS_DIR="$(cd "$ROOT/../.." && pwd)"
else
    EWOKOS_DIR="$ROOT/../ewokos"
fi
EWOK_SDK="${EWOKOS_SDK:-$EWOKOS_DIR/system/build_aarch64/virt}"
if [ -z "${EWOK_TC:-}" ]; then
    CC_PATH="$(command -v aarch64-none-elf-gcc 2>/dev/null || true)"
    if [ -n "$CC_PATH" ]; then
        EWOK_TC="$(dirname "$CC_PATH")"
    fi
fi
if [ -z "${EWOK_TC:-}" ] || [ ! -x "$EWOK_TC/aarch64-none-elf-gcc" ]; then
    echo "error: aarch64-none-elf-gcc not found. Add arm-gnu-toolchain bin/ to PATH or set EWOK_TC=..." >&2
    exit 1
fi
if [ ! -d "$EWOK_SDK/include" ]; then
    echo "error: EwokOS SDK not found at $EWOK_SDK. Set EWOKOS_DIR or EWOKOS_SDK." >&2
    exit 1
fi
EWOK_SDK="$(cd "$EWOK_SDK" && pwd)"
EWOK_TC="$(cd "$EWOK_TC" && pwd)"

EWOK_CC="$EWOK_TC/aarch64-none-elf-gcc"
EWOK_AR="$EWOK_TC/aarch64-none-elf-ar"
EWOK_LD="$EWOK_TC/aarch64-none-elf-ld"
EWOK_OBJCOPY="$EWOK_TC/aarch64-none-elf-objcopy"
EWOK_OBJDUMP="$EWOK_TC/aarch64-none-elf-objdump"
EWOK_STRIP="$EWOK_TC/aarch64-none-elf-strip"
LIBGCC="$("$EWOK_CC" -print-libgcc-file-name)"

OUT_DIR="${EWOK_OUT:-$ROOT/build/ewokos/aarch64}"
BOARD_BSP_LIBS="${BOARD_BSP_LIBS:--lbsp -larch_virt}"
OBJ_DIR="$OUT_DIR/obj/rust-apps/$PKG"
mkdir -p "$OBJ_DIR"

export EWOK_DESK_EXTERNAL_LINK=1
export EWOK_SOKOL_EXTERNAL_LINK=1
CARGO_PROFILE="release"
if [ "$MODE" = "nsh-ui" ] || [ "$MODE" = "zygote" ] || [ "$MODE" = "ui-plugin" ]; then
    CARGO_PROFILE="release-small"
fi

# ---------------------------------------------------------------------------
# Ultra-thin #![no_std] .so UI plugin for EwokOS libdl (/bin/rust-zygote)
# ---------------------------------------------------------------------------
if [ "$MODE" = "ui-plugin" ]; then
    EWOK_READELF="$EWOK_TC/aarch64-none-elf-readelf"
    echo "[rust-app:ewokos:ui-plugin] cargo build --profile $CARGO_PROFILE --target aarch64-unknown-none -p $PKG --lib"
    # Use bare-metal aarch64-unknown-none if installed, else aarch64-unknown-linux-musl
    # (for #![no_std] crates both emit pure AArch64 PIC code with zero TLS/std).
    PLUGIN_RUST_TARGET="aarch64-unknown-linux-musl"
    # shellcheck disable=SC2086
    CC_aarch64_unknown_linux_musl="$EWOK_CC" \
    AR_aarch64_unknown_linux_musl="$EWOK_AR" \
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$RUST_ABI_DIR/rust_cdylib_linker.sh" \
    RUSTFLAGS="-C linker-flavor=ld.lld -C link-arg=--unresolved-symbols=ignore-all -C link-arg=--allow-shlib-undefined -C target-feature=-crt-static -C panic=abort -C force-unwind-tables=no -C relocation-model=pic -C code-model=small" \
    cargo build --profile "$CARGO_PROFILE" --target "$PLUGIN_RUST_TARGET" -p "$PKG" --lib $CARGO_EXTRA

    RUST_TARGET_BASE="${CARGO_TARGET_DIR:-$ROOT/target}"
    if [ -n "$MANIFEST" ] && [ -z "${CARGO_TARGET_DIR:-}" ]; then
        RUST_TARGET_BASE="$(cd "$(dirname "$MANIFEST")" && pwd)/target"
    fi
    RUST_LIB="$RUST_TARGET_BASE/$PLUGIN_RUST_TARGET/$CARGO_PROFILE/lib${LIB_NAME}.a"
    if [ ! -f "$RUST_LIB" ]; then
        echo "error: expected staticlib at $RUST_LIB" >&2
        exit 1
    fi

    RUST_LIB_CLEAN="$OBJ_DIR/lib${LIB_NAME}_plugin.a"
    "$EWOK_OBJCOPY" --strip-debug \
        --remove-section=.eh_frame \
        --remove-section=.eh_frame_hdr \
        --remove-section=.gcc_except_table \
        "$RUST_LIB" "$RUST_LIB_CLEAN"

    echo "[rust-app:ewokos:ui-plugin] linking ET_DYN .so $OUT_ABS"
    PLUGIN_VER_SCRIPT="$OBJ_DIR/ewok_ui_plugin.ver"
    cat > "$PLUGIN_VER_SCRIPT" <<'EOF'
{
  global:
    ewok_ui_plugin_main;
  local:
    *;
};
EOF
    "$EWOK_CC" -march=armv8-a -fPIC -shared -nostdlib \
        -Wl,--hash-style=sysv \
        -Wl,--gc-sections \
        -Wl,--as-needed \
        -Wl,--version-script="$PLUGIN_VER_SCRIPT" \
        -Wl,-u,ewok_ui_plugin_main \
        -Wl,-soname,"$(basename "$OUT_ABS")" \
        "$RUST_LIB_CLEAN" \
        "$LIBGCC" \
        -o "${OUT_ABS}.unstripped"

    # Strict EwokOS libdl compliance audits:
    #   1. ET_DYN shared object
    #   2. Zero PT_TLS segments (EwokOS libdl rejects TLS)
    #   3. SysV DT_HASH present (required by EwokOS libdl symbol lookup)
    #   4. Zero direct svc instructions
    if ! "$EWOK_READELF" -h "${OUT_ABS}.unstripped" | grep -q 'Type:[[:space:]]*DYN'; then
        echo "ERROR: ${OUT_ABS}.unstripped is not ET_DYN!" >&2
        exit 1
    fi
    if "$EWOK_READELF" -l "${OUT_ABS}.unstripped" | grep -q '^[[:space:]]*TLS'; then
        echo "ERROR: ${OUT_ABS}.unstripped contains PT_TLS (unsupported by EwokOS libdl)!" >&2
        exit 1
    fi
    if ! "$EWOK_READELF" -d "${OUT_ABS}.unstripped" | grep -q '(HASH)'; then
        echo "ERROR: ${OUT_ABS}.unstripped is missing SysV DT_HASH!" >&2
        exit 1
    fi
    if "$EWOK_READELF" -d "${OUT_ABS}.unstripped" | grep -q '(TEXTREL)'; then
        echo "ERROR: ${OUT_ABS}.unstripped contains DT_TEXTREL (violates W^X)!" >&2
        exit 1
    fi
    if "$EWOK_READELF" --dyn-syms "${OUT_ABS}.unstripped" | grep -q 'UND rust_eh_personality'; then
        echo "ERROR: ${OUT_ABS}.unstripped references rust_eh_personality (unwind tables leaked)!" >&2
        exit 1
    fi
    SVC_CNT=$("$EWOK_OBJDUMP" -d "${OUT_ABS}.unstripped" | grep -cE '\bsvc\b' || true)
    echo "[rust-app:ewokos:ui-plugin] audit OK (ET_DYN, no PT_TLS, SysV DT_HASH, no TEXTREL, svc=$SVC_CNT)"
    if [ "$SVC_CNT" -gt 0 ]; then
        echo "ERROR: unexpected svc instructions ($SVC_CNT) in plugin ${OUT_ABS}.unstripped!" >&2
        exit 1
    fi

    cp "${OUT_ABS}.unstripped" "$OUT_ABS"
    "$EWOK_STRIP" --strip-unneeded "$OUT_ABS"
    rm -f "${OUT_ABS}.unstripped"
    ls -lh "$OUT_ABS"
    exit 0
fi

echo "[rust-app:ewokos:$MODE] cargo build --profile $CARGO_PROFILE --target aarch64-unknown-linux-musl -p $PKG --lib"
# shellcheck disable=SC2086
CC_aarch64_unknown_linux_musl="$EWOK_CC" \
AR_aarch64_unknown_linux_musl="$EWOK_AR" \
CFLAGS_aarch64_unknown_linux_musl="-march=armv8-a -I$EWOK_SDK/include -D__ewokos__=1 -DDESK_OS_EWOKOS=1 -mno-outline-atomics -include $RUST_ABI_DIR/ewok_compat.h" \
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$RUST_ABI_DIR/rust_cdylib_linker.sh" \
RUSTFLAGS="-C linker-flavor=ld.lld -C link-arg=--unresolved-symbols=ignore-all -C link-arg=--allow-shlib-undefined -C target-feature=-crt-static -C panic=abort -C relocation-model=pic --cfg rustix_use_libc" \
cargo build --profile "$CARGO_PROFILE" --target aarch64-unknown-linux-musl -p "$PKG" --lib $CARGO_EXTRA

RUST_TARGET_BASE="${CARGO_TARGET_DIR:-$ROOT/target}"
if [ -n "$MANIFEST" ] && [ -z "${CARGO_TARGET_DIR:-}" ]; then
    RUST_TARGET_BASE="$(cd "$(dirname "$MANIFEST")" && pwd)/target"
fi
RUST_LIB="$RUST_TARGET_BASE/aarch64-unknown-linux-musl/$CARGO_PROFILE/lib${LIB_NAME}.a"
if [ ! -f "$RUST_LIB" ]; then
    echo "error: expected staticlib at $RUST_LIB" >&2
    exit 1
fi

RUST_LIB_EWOK="$OBJ_DIR/lib${LIB_NAME}_ewok.a"
"$EWOK_OBJCOPY" --strip-debug \
    --redefine-syms="$RUST_ABI_DIR/musl_redefine.syms" \
    "$RUST_LIB" \
    "$RUST_LIB_EWOK"

CFLAGS_EWOK="-march=armv8-a -Wall -Wextra -fPIC -fno-builtin-memcpy -fno-builtin-memmove -fno-builtin-memset -Wno-unused-parameter -mno-outline-atomics -std=gnu11 -D__ewokos__=1 -DDESK_OS_EWOKOS=1 -O3 -I$EWOK_SDK/include"

ENTRY_SRC="$RUST_ABI_DIR/rust_main_entry.c"
if [ "$MODE" = "zygote" ]; then
    ENTRY_SRC="$ROOT/rust/ewok-rust-zygote/csrc/rust_zygote_entry.c"
fi

# shellcheck disable=SC2086
"$EWOK_CC" $CFLAGS_EWOK -c "$ENTRY_SRC" -o "$OBJ_DIR/rust_main_entry.o"
# shellcheck disable=SC2086
"$EWOK_CC" $CFLAGS_EWOK -c "$RUST_ABI_DIR/musl_shim.c" -o "$OBJ_DIR/musl_shim.o"

GUI_LINK=""
EWOK_EXTRA_LIBS=""
EWOK_DL_LIB=""
if [ "$MODE" = "gui" ] || [ "$MODE" = "sokol" ] || [ "$MODE" = "nsh-ui" ] || [ "$MODE" = "zygote" ]; then
    if [ ! -f "$OUT_DIR/libdesk.a" ] || [ ! -f "$OUT_DIR/libplatform.a" ]; then
        echo "error: $OUT_DIR/libdesk.a or libplatform.a not found (run 'make ewokos-base' first)" >&2
        exit 1
    fi
    # shellcheck disable=SC2086
    "$EWOK_CC" $CFLAGS_EWOK \
        -I"$ROOT/libs/protocol/include" \
        -I"$ROOT/libs/protocol/include/desk" \
        -I"$ROOT/libs/platform/include" \
        -I"$ROOT/libs/libdesk/include" \
        -c "$ROOT/rust/ewok-desk/csrc/ewok_desk_shim.c" \
        -o "$OBJ_DIR/ewok_desk_shim.o"
    GUI_LINK="$OBJ_DIR/ewok_desk_shim.o $OUT_DIR/libdesk.a $OUT_DIR/libplatform.a"
fi
if [ "$MODE" = "sokol" ]; then
    if [ ! -f "$OUT_DIR/libsokol.a" ]; then
        echo "error: $OUT_DIR/libsokol.a not found (run 'make $OUT_DIR/libsokol.a' first)" >&2
        exit 1
    fi
    # shellcheck disable=SC2086
    "$EWOK_CC" $CFLAGS_EWOK \
        -DEWOK_SOKOL_WITH_XWIN=1 \
        -I"$ROOT/libs/libsokol/include" \
        -c "$ROOT/rust/ewok-sokol/csrc/ewok_sokol_shim.c" \
        -o "$OBJ_DIR/ewok_sokol_shim.o"
    GUI_LINK="$OBJ_DIR/ewok_sokol_shim.o $OUT_DIR/libsokol.a $GUI_LINK"
    # Link libx + libgraph + libfont so the binary runs natively in BOTH ewokos-desktop (/dev/desk)
    # and EwokOS X desktop (/dev/x via xapps).
    EWOK_EXTRA_LIBS="-lx -ldisplayman -ldisplay -lgraph -lfont -lfreetype -liconbuf -lg2dclient -lpng -ljpeg -lgif -ltga -lsvg -lz"
fi
if [ "$MODE" = "nsh-ui" ] || [ "$MODE" = "zygote" ]; then
    if [ ! -f "$OUT_DIR/libdui.a" ]; then
        echo "error: $OUT_DIR/libdui.a not found (run 'make ewokos-base' first)" >&2
        exit 1
    fi
    # shellcheck disable=SC2086
    "$EWOK_CC" $CFLAGS_EWOK \
        -I"$ROOT/libs/protocol/include" \
        -I"$ROOT/libs/protocol/include/desk" \
        -I"$ROOT/libs/platform/include" \
        -I"$ROOT/libs/libdui/include" \
        -c "$ROOT/rust/ewok-nsh-ui/csrc/ewok_dui_shim.c" \
        -o "$OBJ_DIR/ewok_dui_shim.o"
    GUI_LINK="$OBJ_DIR/ewok_dui_shim.o $OUT_DIR/libdui.a $GUI_LINK"
    EWOK_EXTRA_LIBS="-ldisplayman -ldisplay -lgraph -lfont -lfreetype -liconbuf -lg2dclient -lpng -ljpeg -lgif -ltga -lsvg -lz"
fi
if [ "$MODE" = "zygote" ]; then
    # -ldl MUST precede the EWOK_LIBC group so its generated host ABI table
    # extracts every libc/libewoksys member that loaded .so plugins may call.
    EWOK_DL_LIB="-ldl"
fi

echo "[rust-app:ewokos:$MODE] linking $OUT_ABS"
# shellcheck disable=SC2086
"$EWOK_LD" -T "$RUST_ABI_DIR/ewok_rust.ld" --gc-sections \
    "$OBJ_DIR/rust_main_entry.o" \
    "$OBJ_DIR/musl_shim.o" \
    "$RUST_LIB_EWOK" \
    $GUI_LINK \
    -L"$EWOK_SDK/lib" \
    -lsocket \
    $EWOK_EXTRA_LIBS \
    $BOARD_BSP_LIBS \
    $EWOK_DL_LIB \
    --start-group -lewoksys -lc -lgloss -lopenlibm "$LIBGCC" --end-group \
    -o "${OUT_ABS}.unstripped"

SVC_CNT=$("$EWOK_OBJDUMP" -d "${OUT_ABS}.unstripped" | grep -cE '\bsvc\b' || true)
echo "[rust-app:ewokos:$MODE] total svc instructions: $SVC_CNT (expected <= 8, EwokOS syscalls only)"
if [ "$SVC_CNT" -gt 8 ]; then
    echo "ERROR: unexpected Linux svc instructions detected in ${OUT_ABS}.unstripped!" >&2
    exit 1
fi

cp "${OUT_ABS}.unstripped" "$OUT_ABS"
"$EWOK_STRIP" --strip-all "$OUT_ABS"
rm -f "${OUT_ABS}.unstripped"
ls -lh "$OUT_ABS"
