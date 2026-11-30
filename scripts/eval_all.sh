#!/usr/bin/env bash
# Evaluasi objektif semua preset bawaan dengan sinyal sintetis.
# Hasil hanya metrik objektif (level, reduksi noise di jeda, THD, latensi);
# bukan penilaian "enak didengar". Pemakaian: scripts/eval_all.sh [berkas-keluaran]
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q --release -p dsp-cli
out="${1:-/dev/stdout}"
{
  echo "# Evaluasi objektif preset bawaan ($(date -u +%Y-%m-%d), Linux, sinyal sintetis)"
  for id in $(./target/release/dsp-cli presets | awk '{print $1}'); do
    echo
    ./target/release/dsp-cli eval --preset "$id"
  done
} > "$out"
