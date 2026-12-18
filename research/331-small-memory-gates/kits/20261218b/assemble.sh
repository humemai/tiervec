#!/usr/bin/env bash
# Builds the folder of kit tiervec-small-memory-rust-20261218b: ./assemble.sh <tiervec checkout> <commit> <destination folder (new, empty)>
# The kit's own files (README.txt, config.env, dropcache.py, run_ab.sh, check_data.py) come from this folder; score.py is the one of research/331-small-memory-gates; src/rust and
# results/331/bars.properties are `git archive` of <commit>; COMMIT names it; SHA256SUMS covers all of them.
set -euo pipefail
REPO="${1:?tiervec checkout}"; COMMIT="${2:?commit}"; DEST="${3:?destination}"
HERE="$(cd "$(dirname "$0")" && pwd)"
[ ! -e "$DEST" ] || [ -z "$(ls -A "$DEST")" ] || { echo "$DEST is not empty" >&2; exit 2; }
mkdir -p "$DEST/src"
for f in README.txt config.env dropcache.py run_ab.sh check_data.py; do cp "$HERE/$f" "$DEST/$f"; done
cp "$HERE/../../score.py" "$DEST/score.py"
FULL="$(git -C "$REPO" rev-parse "${COMMIT}^{commit}")"
printf '%s\n' "$FULL" > "$DEST/COMMIT"
sed -i "s/@COMMIT@/$FULL/" "$DEST/README.txt"
git -C "$REPO" archive "$FULL" rust results/331/bars.properties | tar -x -C "$DEST/src"
mv "$DEST/src/results" "$DEST/results"
(cd "$DEST" && find . -type f ! -name SHA256SUMS | LC_ALL=C sort | xargs sha256sum > SHA256SUMS)
echo "kit folder ready: $DEST ($(wc -l < "$DEST/SHA256SUMS") files in SHA256SUMS)"
