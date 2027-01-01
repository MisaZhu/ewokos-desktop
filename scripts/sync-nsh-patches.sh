#!/usr/bin/env bash
# sync-nsh-patches.sh — Idempotently apply or verify desktop's local
# patch stack on top of an upstream NSH checkout (auto-detects third_party/nsh,
# ../nsh, or ../../../nsh).
#
# Usage:
#   ./scripts/sync-nsh-patches.sh            # Apply any unapplied patches
#   ./scripts/sync-nsh-patches.sh --check    # Verify all patches are applied (CI / pre-build)
#   ./scripts/sync-nsh-patches.sh --status   # Print NSH version, QuickJS bytecode version & patch status
#
# Environment:
#   NSH_DIR   Path to upstream NSH checkout (default: auto-detected)

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
if [[ -z "${NSH_DIR:-}" ]]; then
    if [[ -f "$REPO_ROOT/third_party/nsh/Cargo.toml" ]]; then
        NSH_DIR="$REPO_ROOT/third_party/nsh"
    elif [[ -f "$REPO_ROOT/../nsh/Cargo.toml" ]]; then
        NSH_DIR="$(cd "$REPO_ROOT/../nsh" && pwd)"
    elif [[ -f "$REPO_ROOT/../../../nsh/Cargo.toml" ]]; then
        NSH_DIR="$(cd "$REPO_ROOT/../../../nsh" && pwd)"
    else
        NSH_DIR="$(cd "$REPO_ROOT/.." && pwd)/nsh"
    fi
fi
PATCH_DIR="$REPO_ROOT/patches/nsh"

MODE="apply"
while [[ $# -gt 0 ]]; do
    case "$1" in
        --check)  MODE="check"; shift ;;
        --status) MODE="status"; shift ;;
        --apply)  MODE="apply"; shift ;;
        -h|--help)
            sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "Unknown option: $1" >&2
            exit 2
            ;;
    esac
done

if [[ ! -f "$NSH_DIR/Cargo.toml" ]]; then
    echo "ERROR: NSH_DIR does not look like an NSH checkout: $NSH_DIR" >&2
    exit 1
fi

NSH_VER="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$NSH_DIR/Cargo.toml" | head -n1)"
BC_VER="$(sed -n 's/.*BYTECODE_VERSION[^"]*"\([^"]*\)".*/\1/p' "$NSH_DIR/crates/nsh-js/src/bytecode.rs" 2>/dev/null | head -n1 || true)"

echo "nsh checkout : $NSH_DIR (v${NSH_VER:-unknown})"
if [[ -n "$BC_VER" ]]; then
    echo "qjs bytecode : $BC_VER"
fi

shopt -s nullglob
PATCHES=("$PATCH_DIR"/*.patch)
if [[ ${#PATCHES[@]} -eq 0 ]]; then
    echo "patches      : none under $PATCH_DIR"
    exit 0
fi

missing=0
conflicts=0

for p in "${PATCHES[@]}"; do
    name="$(basename "$p")"
    # 1) Already applied? (reverse dry-run succeeds cleanly without fuzz issues)
    # Without --forward BSD patch can silently undo -R in batch mode, reporting
    # even a missing patch as applied (leaving runtime APIs unavailable).
    if patch -d "$NSH_DIR" -p1 -R --forward --batch --dry-run -s < "$p" >/dev/null 2>&1; then
        echo "  [applied]  $name"
        continue
    fi
    # 2) Can it be applied cleanly?
    if patch -d "$NSH_DIR" -p1 --forward --batch --dry-run -s < "$p" >/dev/null 2>&1; then
        case "$MODE" in
            apply)
                patch -d "$NSH_DIR" -p1 --forward --batch -s < "$p"
                echo "  [patched]  $name"
                ;;
            check)
                echo "  [missing]  $name (run: ./scripts/sync-nsh-patches.sh)" >&2
                missing=$((missing + 1))
                ;;
            status)
                echo "  [pending]  $name"
                ;;
        esac
    else
        echo "  [CONFLICT] $name — upstream NSH may have changed or adopted this fix; inspect manually!" >&2
        conflicts=$((conflicts + 1))
    fi
done

if [[ $conflicts -gt 0 ]]; then
    exit 1
fi
if [[ "$MODE" == "check" && $missing -gt 0 ]]; then
    exit 1
fi
