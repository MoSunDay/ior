#!/usr/bin/env bash
# Reproducibly compile the MIT-licensed domain `.ior` packs and retrain
# `data/dicts/core.gram` from `core.ior` + domain packs + `modern-corpus.txt`.
#
# Usage:
#   scripts/build-domains-and-gram.sh
set -euo pipefail
cd "$(dirname "$0")/.."

echo "building domain packs..."
cargo run --release -p dict-tools -- bundle \
  data/dicts/domain-it-ai.tsv \
  -o data/dicts/domain-it-ai.ior \
  --lenient

cargo run --release -p dict-tools -- bundle \
  data/dicts/domain-office.tsv \
  -o data/dicts/domain-office.ior \
  --lenient

echo "training data/dicts/core.gram (<= 10 MiB budget)..."
cargo run --release -p dict-tools -- train \
  data/dicts/core.ior \
  data/dicts/core.gram \
  --extra data/dicts/domain-it-ai.ior \
  --extra data/dicts/domain-office.ior \
  --corpus data/dicts/modern-corpus.txt \
  --corpus-weight 20000 \
  --min-bigram 150 \
  --min-trigram 150

cargo run --release -p dict-tools -- lminspect data/dicts/core.gram
