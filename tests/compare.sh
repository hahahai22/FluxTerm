#!/usr/bin/env bash
# Build both versions with the same locked dependencies and release profile.
set -euo pipefail
root=$PWD
export CARGO_TARGET_DIR="$root/target"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for rev in a4565777be43a983c68394f265f420150cfc8805 HEAD; do
  mkdir "$work/$rev"
  git archive "$rev" | tar -x -C "$work/$rev"
  (
    cd "$work/$rev"
    for source in lib main; do
      cat "$root/tests/measure.bench" "$root/tests/$source.bench" >> "src/$source.rs"
    done
    echo "METRIC revision $rev"
    cargo test --locked --release --lib --bin fluxterm profile_work -- --nocapture --test-threads=1
  )
done
