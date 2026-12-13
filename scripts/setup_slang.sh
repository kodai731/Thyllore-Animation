#!/usr/bin/env bash
# Installs the slangc release pinned in crates/thyllore-shader-manifest/Cargo.toml into SLANG_ROOT
# (default ~/.local/slang) for CI and fresh machines; build.rs refuses any other version.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PINNED_VERSION="$(awk -F'"' '/^\[package.metadata.slang\]/ { in_slang = 1; next } /^\[/ { in_slang = 0 } in_slang && /^version = / { print $2; exit }' "$REPO_ROOT/crates/thyllore-shader-manifest/Cargo.toml")"
if [[ -z "$PINNED_VERSION" ]]; then
    echo "no [package.metadata.slang] version in crates/thyllore-shader-manifest/Cargo.toml" >&2
    exit 2
fi
SLANG_VERSION="${SLANG_VERSION:-$PINNED_VERSION}"
SLANG_ROOT="${SLANG_ROOT:-$HOME/.local/slang}"

case "$(uname -s)-$(uname -m)" in
    Linux-x86_64)   ASSET="slang-${SLANG_VERSION}-linux-x86_64.tar.gz" ;;
    Linux-aarch64)  ASSET="slang-${SLANG_VERSION}-linux-aarch64.tar.gz" ;;
    Darwin-arm64)   ASSET="slang-${SLANG_VERSION}-macos-aarch64.zip" ;;
    Darwin-x86_64)  ASSET="slang-${SLANG_VERSION}-macos-x86_64.zip" ;;
    MINGW*|MSYS*|CYGWIN*) ASSET="slang-${SLANG_VERSION}-windows-x86_64.zip" ;;
    *) echo "unsupported platform: $(uname -s)-$(uname -m)" >&2; exit 2 ;;
esac

source "$REPO_ROOT/scripts/lib/github_release.sh"

# unzip keeps the executable bits and symlinks of the macOS archive; python's zipfile drops both,
# so it only serves runners without unzip (the Windows image).
extract_zip() {
    local archive="$1" destination="$2"

    if command -v unzip > /dev/null; then
        unzip -q "$archive" -d "$destination"
        return
    fi

    local python
    python="$(command -v python || command -v python3)"
    "$python" -m zipfile -e "$archive" "$destination"
}

if [[ -x "$SLANG_ROOT/bin/slangc" ]] && "$SLANG_ROOT/bin/slangc" -v 2>&1 | grep -q "$SLANG_VERSION"; then
    echo "slangc $SLANG_VERSION already at $SLANG_ROOT"
else
    TMP="$(mktemp -d)"
    download_github_release_asset shader-slang/slang "v${SLANG_VERSION}" "$ASSET" "$TMP"
    rm -rf "$SLANG_ROOT"
    mkdir -p "$SLANG_ROOT"
    case "$ASSET" in
        *.tar.gz) tar -xzf "$TMP/$ASSET" -C "$SLANG_ROOT" ;;
        *.zip)    extract_zip "$TMP/$ASSET" "$SLANG_ROOT" ;;
    esac
    rm -rf "$TMP"
    echo "installed slangc $SLANG_VERSION to $SLANG_ROOT"
fi

if [[ -n "${GITHUB_ENV:-}" ]]; then
    echo "SLANG_ROOT=$SLANG_ROOT" >> "$GITHUB_ENV"
fi
