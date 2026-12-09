#!/usr/bin/env bash
# Install the prebuilt core dictionary (.ior) and character n-gram model
# (.gram) where ior looks for them on Linux (fcitx5) or macOS (IMK).
# Pass `--user` on Linux to install into $XDG_DATA_HOME (no sudo); on macOS
# installs directly into ~/Library/Application Support/ior (no sudo needed).
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "$(uname -s)" = "Darwin" ]; then
  dest="${IOR_DATA_DIR:-$HOME/Library/Application Support/ior}"
  mkdir -p "$dest"
  install -m644 data/dicts/core.ior "$dest/core.ior"
  install -m644 data/dicts/core.gram "$dest/core.gram"
elif [[ "${1:-}" == "--user" ]]; then
  dest="${XDG_DATA_HOME:-$HOME/.local/share}/fcitx5/ior"
  mkdir -p "$dest"
  install -m644 data/dicts/core.ior "$dest/core.ior"
  install -m644 data/dicts/core.gram "$dest/core.gram"
else
  dest="/usr/share/fcitx5/ior"
  sudo mkdir -p "$dest"
  sudo install -m644 data/dicts/core.ior "$dest/core.ior"
  sudo install -m644 data/dicts/core.gram "$dest/core.gram"
fi
echo "installed: $dest/core.ior"
echo "installed: $dest/core.gram"
