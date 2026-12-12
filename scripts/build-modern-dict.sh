#!/usr/bin/env bash
# Reproducibly build the modern simplified Chinese `core.ior` dictionary from
# pinned open-source Rime sources (iDvel/rime-ice, GPL-3.0) using
# `dict-tools bundle`. Raw upstream `.dict.yaml` files are cached in a
# temporary directory and never committed to the repo.
#
# Usage:
#   scripts/build-modern-dict.sh [output.ior]
#
# Environment overrides:
#   RIME_ICE_REF     - pinned git commit (default: 31ab2d1b4d0b12e94ec7346d9994998c4b02ff25)
#   CACHE_DIR        - download cache dir (default: ${TMPDIR:-/tmp}/ior-rime-ice-<shortref>)
#   MAX_LEN          - max phrase length in chars (default: 6)
#   MIN_FREQ         - minimum multi-char phrase freq (default: 100; single chars always kept)
#   MAX_PHRASE_FREQ  - upper clamp for multi-char phrase freq (default: 600000)
set -euo pipefail
cd "$(dirname "$0")/.."

RIME_ICE_REF="${RIME_ICE_REF:-31ab2d1b4d0b12e94ec7346d9994998c4b02ff25}"
CACHE_DIR="${CACHE_DIR:-${TMPDIR:-/tmp}/ior-rime-ice-${RIME_ICE_REF:0:12}}"
MAX_LEN="${MAX_LEN:-6}"
MIN_FREQ="${MIN_FREQ:-100}"
MAX_PHRASE_FREQ="${MAX_PHRASE_FREQ:-600000}"
OUT="${1:-data/dicts/core.ior}"
BASE_URL="https://raw.githubusercontent.com/iDvel/rime-ice/${RIME_ICE_REF}/cn_dicts"

FILES=(
  "8105.dict.yaml"
  "base.dict.yaml"
  "ext.dict.yaml"
  "others.dict.yaml"
)

mkdir -p "$CACHE_DIR"
inputs=()
for f in "${FILES[@]}"; do
  dest="${CACHE_DIR}/${f}"
  if [ ! -s "$dest" ]; then
    echo "downloading ${f} (rime-ice @ ${RIME_ICE_REF:0:12})..."
    curl -fsSL --retry 3 "${BASE_URL}/${f}" -o "${dest}.tmp"
    mv "${dest}.tmp" "$dest"
  fi
  inputs+=("$dest")
done

echo "compiling modern .ior -> ${OUT} (max-len=${MAX_LEN}, min-freq=${MIN_FREQ}, max-phrase-freq=${MAX_PHRASE_FREQ})..."
cargo run --release -p dict-tools -- bundle \
  "${inputs[@]}" \
  -o "$OUT" \
  --simplify \
  --lenient \
  --max-len "$MAX_LEN" \
  --min-freq "$MIN_FREQ" \
  --max-phrase-freq "$MAX_PHRASE_FREQ"

python3 scripts/dict_quality_probe.py "$OUT"
