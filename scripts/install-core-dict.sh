#!/usr/bin/env bash
# Install the prebuilt core dictionary (.ior), character n-gram model (.gram),
# and optionally pluggable domain packs (`--with-domains`) where ior looks for
# them on Linux (fcitx5) or macOS (IMK).
#
# Usage:
#   scripts/install-core-dict.sh [--user] [--with-domains] [--dest <dir>]
#
# Modes:
#   --user          Install to $XDG_DATA_HOME/fcitx5/ior on Linux (no sudo)
#   --with-domains  Also install domain-it-ai.ior and domain-office.ior
#   --dest <dir>    Install to an explicit directory (no sudo; useful for staging/tests)
#   (default)       macOS: ~/Library/Application Support/ior; Linux: /usr/share/fcitx5/ior (sudo)
set -euo pipefail
cd "$(dirname "$0")/.."

USER_MODE=0
WITH_DOMAINS=0
CUSTOM_DEST=""

while [ $# -gt 0 ]; do
  case "$1" in
    --user)
      USER_MODE=1
      shift
      ;;
    --with-domains)
      WITH_DOMAINS=1
      shift
      ;;
    --dest)
      if [ $# -lt 2 ]; then
        echo "error: --dest requires a directory path" >&2
        exit 2
      fi
      CUSTOM_DEST="$2"
      shift 2
      ;;
    -h|--help)
      sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "error: unknown argument '$1' (try --help)" >&2
      exit 2
      ;;
  esac
done

USE_SUDO=0
if [ -n "$CUSTOM_DEST" ]; then
  dest="$CUSTOM_DEST"
elif [ "$(uname -s)" = "Darwin" ]; then
  dest="${IOR_DATA_DIR:-$HOME/Library/Application Support/ior}"
elif [ "$USER_MODE" -eq 1 ]; then
  dest="${XDG_DATA_HOME:-$HOME/.local/share}/fcitx5/ior"
else
  dest="/usr/share/fcitx5/ior"
  USE_SUDO=1
fi

run_cmd() {
  if [ "$USE_SUDO" -eq 1 ]; then
    sudo "$@"
  else
    "$@"
  fi
}

install_file() {
  local src="$1"
  local name="$2"
  run_cmd install -m644 "$src" "$dest/$name"
  echo "installed: $dest/$name"
}

run_cmd mkdir -p "$dest"
install_file "data/dicts/core.ior" "core.ior"
install_file "data/dicts/core.gram" "core.gram"

if [ "$WITH_DOMAINS" -eq 1 ]; then
  for pack in domain-it-ai.ior domain-office.ior domain-daily.ior; do
    if [ ! -f "data/dicts/$pack" ]; then
      echo "error: missing data/dicts/$pack (run scripts/build-domains-and-gram.sh first)" >&2
      exit 1
    fi
    install_file "data/dicts/$pack" "$pack"
  done
  echo 'tip: enable domain packs in config.toml under [dict]:'
  echo '     layers = ["core.ior", "domain-it-ai.ior", "domain-office.ior", "domain-daily.ior"]'
fi
