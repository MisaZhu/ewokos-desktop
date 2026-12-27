#!/bin/sh
# Fast in-place sync of /apps/* (package.json + app/widget/service/skill trees +
# bundle.nshb) and /etc/desk/* configs into an existing ext3 EwokOS disk image
# using e2fsprogs debugfs -w (typically < 0.2s).
#
# Checks existing directories first so `mkdir` is never called on an existing
# directory (which would leave an unconnected directory inode in debugfs).
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

IMG="${1:-build/deploy/root_aarch64-desk.img}"
if [ -z "${E2FSPROGS:-}" ]; then
    for d in /opt/homebrew/opt/e2fsprogs/sbin /usr/local/opt/e2fsprogs/sbin /sbin /usr/sbin; do
        if [ -x "$d/debugfs" ]; then
            E2FSPROGS="$d"
            break
        fi
    done
fi
DEBUGFS="${E2FSPROGS:+$E2FSPROGS/}debugfs"

if [ ! -f "$IMG" ]; then
    echo "sync-image-apps: $IMG does not exist — run 'make deploy-image' first" >&2
    exit 1
fi

CMDS="$(mktemp /tmp/desk_debugfs_sync.XXXXXX)"
CHECK="$(mktemp /tmp/desk_debugfs_check.XXXXXX)"
NSHB_TMP="$(mktemp -d /tmp/desk_nshb.XXXXXX)"
trap 'rm -rf "$CMDS" "$CHECK" "$NSHB_TMP"' EXIT

PRECOMPILE_BIN="target/release/nsh-precompile"
if [ ! -x "$PRECOMPILE_BIN" ]; then
    cargo build --release -p nsh-precompile >/dev/null 2>&1 || true
fi
if [ -x "$PRECOMPILE_BIN" ]; then
    "$PRECOMPILE_BIN" "apps" "$NSHB_TMP"
fi

# Discover packages via apps/*/package.json (excluding apps/shared and local WIP apps/agent)
if [ -n "${NSH_APPS:-}" ]; then
    APPS="$NSH_APPS"
else
    APPS=""
    for m in apps/*/package.json; do
        [ -f "$m" ] || continue
        a="$(basename "$(dirname "$m")")"
        [ "$a" = "shared" ] || [ "$a" = "agent" ] && continue
        APPS="$APPS $a"
    done
fi

# Collect all candidate directories we need to ensure exist (parent-first order)
DIRS="/etc/desk /etc/desk/themes /usr/system /usr/system/wallpapers /apps"
if [ -d "apps/shared" ]; then
    DIRS="$DIRS /apps/shared"
fi
for app in $APPS; do
    [ -d "apps/$app" ] || continue
    DIRS="$DIRS /apps/$app"
    for d in $(find "apps/$app" -mindepth 1 -type d ! -name 'node_modules' ! -path '*/node_modules/*' ! -name '.*' | sort); do
        rel="${d#apps/$app/}"
        DIRS="$DIRS /apps/$app/$rel"
    done
done

# Query existing directories in a single debugfs invocation
for d in $DIRS; do
    printf 'stat "%s"\n' "$d" >> "$CHECK"
done
STAT_OUT="$("$DEBUGFS" -f "$CHECK" "$IMG" 2>&1 || true)"

dir_exists() {
    printf '%s\n' "$STAT_OUT" | awk -v target="$1" '
        index($0, "stat \"" target "\"") > 0 { hit = 1; next }
        hit && /^Inode:/ { found = 1; exit }
        hit && /File not found|stat "/ { exit }
        END { exit(found ? 0 : 1) }
    '
}

for d in $DIRS; do
    if ! dir_exists "$d"; then
        printf 'mkdir "%s"\n' "$d" >> "$CMDS"
    fi
done

emit_write() {
    printf 'rm "%s"\n' "$2" >> "$CMDS"
    printf 'write "%s" "%s"\n' "$1" "$2" >> "$CMDS"
}

# Sync /etc configs
BOARD_INIT_RD="${BOARD_INIT_RD:-etc/init0.rd}"
BOARD_DISPLAY_JSON="${BOARD_DISPLAY_JSON:-etc/display.json}"
emit_write "$BOARD_INIT_RD" "/etc/init0.rd"
emit_write "etc/desk.json" "/etc/desk.json"
emit_write "$BOARD_DISPLAY_JSON" "/etc/display.json"
for cfg in fonts.json shell.json theme.json session.json apps.json pkg.json ewok-agent.json; do
    [ -f "etc/desk/$cfg" ] || continue
    emit_write "etc/desk/$cfg" "/etc/desk/$cfg"
done
for th in etc/desk/themes/*.json; do
    [ -f "$th" ] || continue
    emit_write "$th" "/etc/desk/themes/$(basename "$th")"
done
for logo in usr/system/logo.png usr/system/logo-mark.png; do
    [ -f "$logo" ] || continue
    emit_write "$logo" "/usr/system/$(basename "$logo")"
done
for wp in usr/system/wallpapers/*.jpg usr/system/wallpapers/*.jpeg usr/system/wallpapers/*.png; do
    [ -f "$wp" ] || continue
    emit_write "$wp" "/usr/system/wallpapers/$(basename "$wp")"
done

# Sync shared library modules
SYNC_COUNT=0
if [ -d "apps/shared" ]; then
    for f in apps/shared/*.tsx apps/shared/*.ts apps/shared/*.jsx apps/shared/*.js apps/shared/package.json; do
        case "$f" in *.test.*|*'*'*) continue ;; esac
        [ -f "$f" ] || continue
        emit_write "$f" "/apps/shared/$(basename "$f")"
        SYNC_COUNT=$((SYNC_COUNT + 1))
    done
fi

# Sync all packages recursively (package.json, app/, service/, widget/, widgets/, skill/, assets/, bundle.nshb)
for app in $APPS; do
    [ -d "apps/$app" ] || continue
    # Remove any legacy nsh.json left from older images
    printf 'rm "/apps/%s/nsh.json"\n' "$app" >> "$CMDS"
    for f in $(find "apps/$app" -type f \( -name '*.tsx' -o -name '*.ts' -o -name '*.jsx' -o -name '*.js' -o -name '*.json' -o -name '*.md' \) ! -name '*.test.*' ! -name '*.d.ts' ! -path '*/node_modules/*' | sort); do
        rel="${f#apps/$app/}"
        emit_write "$f" "/apps/$app/$rel"
        SYNC_COUNT=$((SYNC_COUNT + 1))
    done
    if [ -d "$NSHB_TMP/$app" ]; then
        for b in $(find "$NSHB_TMP/$app" -type f -name 'bundle.nshb' | sort); do
            rel="${b#$NSHB_TMP/$app/}"
            emit_write "$b" "/apps/$app/$rel"
            SYNC_COUNT=$((SYNC_COUNT + 1))
        done
    fi
    if [ -d "apps/$app/assets" ]; then
        for f in $(find "apps/$app/assets" -type f | sort); do
            rel="${f#apps/$app/assets/}"
            emit_write "$f" "/apps/$app/assets/$rel"
        done
    fi
done

"$DEBUGFS" -w -f "$CMDS" "$IMG" >/dev/null 2>&1
echo "synced packages ($APPS) + configs into $IMG ($SYNC_COUNT files, in-place)"
