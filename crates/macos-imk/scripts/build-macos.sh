#!/usr/bin/env bash
# Builds the native macOS InputMethodKit bundle (`ior.app`) linked against
# the shared Rust `ior-ffi` static library (`libior_engine.a`).
#
# Usage:
#   crates/macos-imk/scripts/build-macos.sh [--universal] [--install]
#
# Output:
#   crates/macos-imk/build/ior.app
# With --install:
#   Copies ior.app into ~/Library/Input Methods/ior.app and restarts any
#   running `ior` IM process (first install still needs adding "ior 拼音"
#   in System Settings -> Keyboard -> Input Sources, or logging out/in).
set -euo pipefail

UNIVERSAL=0
INSTALL=0
for arg in "$@"; do
    case "$arg" in
        --universal) UNIVERSAL=1 ;;
        --install) INSTALL=1 ;;
        -h|--help)
            sed -n '2,12p' "$0"
            exit 0
            ;;
        *)
            echo "unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

if [ "$(uname -s)" != "Darwin" ]; then
    echo "error: build-macos.sh must be run on macOS (Darwin)" >&2
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
MACOS_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
ROOT="$(cd "$MACOS_DIR/../.." && pwd)"
BUILD_DIR="$MACOS_DIR/build"
APP_DIR="$BUILD_DIR/ior.app"
CONTENTS="$APP_DIR/Contents"
MACOS_BIN_DIR="$CONTENTS/MacOS"
RESOURCES_DIR="$CONTENTS/Resources"

mkdir -p "$BUILD_DIR"

SWIFT_SOURCES=(
    "$MACOS_DIR/Sources/KeyTranslator.swift"
    "$MACOS_DIR/Sources/AudioCapture.swift"
    "$MACOS_DIR/Sources/CaretLocator.swift"
    "$MACOS_DIR/Sources/CuiSurfaceRenderer.swift"
    "$MACOS_DIR/Sources/CandidatePanel.swift"
    "$MACOS_DIR/Sources/LexiconBridge.swift"
    "$MACOS_DIR/Sources/LexiconSheets.swift"
    "$MACOS_DIR/Sources/LexiconPreferencesView.swift"
    "$MACOS_DIR/Sources/PreferencesWindow.swift"
    "$MACOS_DIR/Sources/IorEngineHost.swift"
    "$MACOS_DIR/Sources/IorInputController.swift"
    "$MACOS_DIR/Sources/main.swift"
)

COMMON_SWIFTC_FLAGS=(
    -O
    -import-objc-header "$MACOS_DIR/Sources/BridgingHeader.h"
    -I "$ROOT/crates/ior-ffi/include"
    -framework Cocoa
    -framework CoreGraphics
    -framework CoreText
    -framework QuartzCore
    -framework InputMethodKit
    -framework Carbon
    -framework AVFoundation
    -framework CoreAudio
)

build_arch() {
    local rust_target="$1"
    local swift_target="$2"
    local out_bin="$3"
    echo "== Building Rust ior-ffi ($rust_target) =="
    (cd "$ROOT" && cargo build --release -p ior-ffi --target "$rust_target")
    local staticlib="$ROOT/target/$rust_target/release/libior_engine.a"
    echo "== Compiling Swift IMK shell ($swift_target) =="
    swiftc "${COMMON_SWIFTC_FLAGS[@]}" \
        -target "$swift_target" \
        "${SWIFT_SOURCES[@]}" \
        "$staticlib" \
        -o "$out_bin"
}

rm -rf "$APP_DIR"
mkdir -p "$MACOS_BIN_DIR" "$RESOURCES_DIR"

if [ "$UNIVERSAL" -eq 1 ]; then
    build_arch "aarch64-apple-darwin" "arm64-apple-macos12.0" "$BUILD_DIR/ior-arm64"
    build_arch "x86_64-apple-darwin"  "x86_64-apple-macos12.0" "$BUILD_DIR/ior-x86_64"
    lipo -create "$BUILD_DIR/ior-arm64" "$BUILD_DIR/ior-x86_64" -output "$MACOS_BIN_DIR/ior"
else
    HOST_ARCH="$(uname -m)"
    if [ "$HOST_ARCH" = "arm64" ]; then
        build_arch "aarch64-apple-darwin" "arm64-apple-macos12.0" "$MACOS_BIN_DIR/ior"
    else
        build_arch "x86_64-apple-darwin" "x86_64-apple-macos12.0" "$MACOS_BIN_DIR/ior"
    fi
fi

cp "$MACOS_DIR/Resources/Info.plist" "$CONTENTS/Info.plist"
cp "$ROOT/assets/ior-48.png" "$RESOURCES_DIR/ior-48.png"
if [ -f "$ROOT/data/dicts/core.ior" ]; then
    cp "$ROOT/data/dicts/core.ior" "$RESOURCES_DIR/core.ior"
fi
if [ -f "$ROOT/data/dicts/core.gram" ]; then
    cp "$ROOT/data/dicts/core.gram" "$RESOURCES_DIR/core.gram"
fi
for pack in "$ROOT"/data/dicts/domain-*.ior; do
    if [ -f "$pack" ]; then
        cp "$pack" "$RESOURCES_DIR/$(basename "$pack")"
    fi
done

# Ad-hoc sign so macOS allows InputMethodKit registration and TCC permissions.
codesign --force --deep --sign - "$APP_DIR"
echo "built: $APP_DIR"

if [ "$INSTALL" -eq 1 ]; then
    DEST="$HOME/Library/Input Methods/ior.app"
    mkdir -p "$HOME/Library/Input Methods"
    rm -rf "$DEST"
    cp -R "$APP_DIR" "$DEST"
    killall ior 2>/dev/null || true
    echo "installed: $DEST"
    echo "Add 'ior 拼音' in System Settings -> Keyboard -> Input Sources (log out/in on first install)."
fi
