#!/usr/bin/env bash
# Builds the kit folder reuse-723-20261218c from a checkout of this branch: bash make_kit.sh <repo root> <output dir>
set -euo pipefail
ROOT="$(cd "${1:?repo root}" && pwd)"; DEST="${2:?output dir}"
K="$ROOT/research/723-reuse/diskann3/kit"; C="$ROOT/research/723-reuse/diskann3"
test -f "$C/Cargo.lock" && test -f "$ROOT/bench/vec1/vec1/vec1.c"
mkdir -p "$DEST"; rm -f "$DEST"/*
tar -C "$ROOT" --exclude=target --exclude=kit --exclude='*.db' --exclude=research/723-reuse/diskann3/results --exclude=research/723-reuse/diskann3/README.md --exclude=research/723-reuse/diskann3/README.in.md --exclude=research/723-reuse/diskann3/gen_readme.sh --exclude=research/723-reuse/diskann3/compare.py --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -cf "$DEST/src.tar" \
  rust bench/vec1/vec1 research/723-reuse/diskann3
PIN="$(sha256sum "$DEST/src.tar" | cut -c1-12)"
sed "s/@PIN@/$PIN/" "$K/config.env" > "$DEST/config.env"
cp "$K/run_ab.sh" "$K/check_smoke.py" "$K/README.txt" "$C/analyze.py" "$DEST/"
uv run --no-project python -I "$K/make_claims.py" "$DEST/claims.tsv"
( cd "$DEST" && sha256sum run_ab.sh check_smoke.py analyze.py config.env README.txt claims.tsv src.tar > SHA256SUMS && bash -n run_ab.sh )
echo "kit in $DEST pin $PIN"
