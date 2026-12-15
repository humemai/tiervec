#!/usr/bin/env bash
# Builds the folder of kit tiervec-small-memory-20261216 for the mini: ./assemble.sh <tiervec checkout> <commit> <destination folder (new, empty)>
# The kit's own files (README.txt, config.env, dropcache.py, run_ab.sh) come from this folder; src/ and results/331/bars.properties are
# `git archive` of <commit> (java/src/main and java/src/bench placed at src/main and src/bench), and SHA256SUMS covers all of them.
set -euo pipefail
REPO="${1:?tiervec checkout}"; COMMIT="${2:?commit}"; DEST="${3:?destination}"
HERE="$(cd "$(dirname "$0")" && pwd)"
[ ! -e "$DEST" ] || [ -z "$(ls -A "$DEST")" ] || { echo "$DEST is not empty" >&2; exit 2; }
mkdir -p "$DEST/src"
for f in README.txt config.env dropcache.py run_ab.sh; do cp "$HERE/$f" "$DEST/$f"; done
sed -i "s/@COMMIT@/$(git -C "$REPO" rev-parse "${COMMIT}^{commit}")/" "$DEST/README.txt"
git -C "$REPO" archive "$COMMIT" java/src/main java/src/bench results/331/bars.properties | tar -x -C "$DEST"
mv "$DEST/java/src/main" "$DEST/src/main"; mv "$DEST/java/src/bench" "$DEST/src/bench"; rmdir "$DEST/java/src" "$DEST/java"
(cd "$DEST" && find . -type f ! -name SHA256SUMS | LC_ALL=C sort | xargs sha256sum > SHA256SUMS)
echo "kit folder ready: $DEST ($(wc -l < "$DEST/SHA256SUMS") files in SHA256SUMS)"
