#!/usr/bin/env bash
# Builds a kit folder from a checkout of this branch.
#   kit of #723:  bash make_kit.sh <repo root> <output dir>
#   kit of #735:  bash make_kit.sh <repo root> <output dir> <label> [<git ref>]
# The kit of #735 (tiervec's search tail, tiervec#735) has two builds that a Worker runs side by side on the same host: one kit folder per build,
# the same claims in both. `<label>` is A or B and names the study (tv-search-20261219a-<label>) and the work folder; when `<git ref>` is given, the
# file rust/src/sqlite.rs of that ref (A: origin/main) replaces the one of the checkout, so that A and B differ in that file only, and the harness, the
# data, the stream and the limits are the same. B adds the claim `cache-tests` (the tests of what a search keeps, which A's sources do not compile).
set -euo pipefail
ROOT="$(cd "${1:?repo root}" && pwd)"; DEST="${2:?output dir}"; LABEL="${3:-}"; REF="${4:-}"
K="$ROOT/research/723-reuse/diskann3/kit"; C="$ROOT/research/723-reuse/diskann3"
test -f "$C/Cargo.lock" && test -f "$ROOT/bench/vec1/vec1/vec1.c"
mkdir -p "$DEST"; rm -f "$DEST"/*
SRC="$ROOT"
if [ -n "$REF" ]; then
  SRC="$(mktemp -d "${TMPDIR:-$HOME/build-scratch/tmp}/make-kit.XXXXXX")"
  trap 'rm -rf "$SRC"' EXIT
  mkdir -p "$SRC/bench/vec1" "$SRC/research/723-reuse"
  tar -C "$ROOT" --exclude=target --exclude='*.db' -cf - rust | tar -C "$SRC" -xf -
  tar -C "$ROOT" -cf - bench/vec1/vec1 | tar -C "$SRC" -xf -
  tar -C "$ROOT" --exclude=target -cf - research/723-reuse/diskann3 research/stream-common | tar -C "$SRC" -xf -
  git -C "$ROOT" show "$REF:rust/src/sqlite.rs" > "$SRC/rust/src/sqlite.rs"
fi
tar -C "$SRC" --exclude=target --exclude=kit --exclude='*.db' --exclude=research/723-reuse/diskann3/results --exclude=research/723-reuse/diskann3/README.md --exclude=research/723-reuse/diskann3/README.in.md --exclude=research/723-reuse/diskann3/gen_readme.sh --exclude=research/723-reuse/diskann3/compare.py --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -cf "$DEST/src.tar" \
  rust bench/vec1/vec1 research/723-reuse/diskann3 research/stream-common
PIN="$(sha256sum "$DEST/src.tar" | cut -c1-12)"
sed "s/@PIN@/$PIN/" "$K/config.env" > "$DEST/config.env"
if [ -n "$LABEL" ]; then
  cat >> "$DEST/config.env" <<EOT
# kit of tiervec#735, build $LABEL: its own work folder (the claims of the two builds must not share one), one lock folder for both (two timed claims never
# share a physical core, whatever the build), the options that the smoke runs
KIT_WORK=\$HOME/build-scratch/tv-search-work-20261219a-$LABEL
KIT_LOCKS=\$HOME/build-scratch/tv-search-locks-20261219a
SMOKE_ARMS="tv tvt"
EOT
fi
cp "$K/run_ab.sh" "$K/check_smoke.py" "$C/analyze.py" "$DEST/"
if [ -n "$LABEL" ]; then
  EXTRA=""; [ "$LABEL" != B ] || EXTRA="cache-tests"
  uv run --no-project python -I "$K/make_claims.py" "$DEST/claims.tsv" "tv-search-20261219a-$LABEL" tv735 $EXTRA
  cp "$K/README-735.txt" "$DEST/README.txt"
else
  cp "$K/README.txt" "$DEST/"
  uv run --no-project python -I "$K/make_claims.py" "$DEST/claims.tsv"
fi
( cd "$DEST" && sha256sum run_ab.sh check_smoke.py analyze.py config.env README.txt claims.tsv src.tar > SHA256SUMS && bash -n run_ab.sh )
echo "kit in $DEST pin $PIN"
