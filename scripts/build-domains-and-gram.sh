#!/usr/bin/env bash
# Reproducibly compile the MIT-licensed domain `.ior` packs and retrain
# `data/dicts/core.gram` from `core.ior` + domain packs + `modern-corpus.txt`.
#
# Usage:
#   scripts/build-domains-and-gram.sh
set -euo pipefail
cd "$(dirname "$0")/.."

echo "building domain packs..."
for name in domain-it-ai domain-office domain-daily; do
  cargo run --release -p dict-tools -- bundle \
    "data/dicts/${name}.tsv" \
    -o "data/dicts/${name}.ior" \
    --lenient
done

echo "training data/dicts/core.gram (<= 10 MiB budget)..."
cargo run --release -p dict-tools -- train \
  data/dicts/core.ior \
  data/dicts/core.gram \
  --extra data/dicts/domain-it-ai.ior \
  --extra data/dicts/domain-office.ior \
  --extra data/dicts/domain-daily.ior \
  --corpus data/dicts/modern-corpus.txt \
  --corpus-weight 25000 \
  --min-bigram 250 \
  --min-trigram 250

cargo run --release -p dict-tools -- lminspect data/dicts/core.gram
