#!/usr/bin/env bash
# Fetches hnswlib at the commit in PIN (Apache-2.0, https://github.com/nmslib/hnswlib) into $HNSWLIB_DIR. The source is never copied into this repository.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
DIR="${HNSWLIB_DIR:-$HOME/build-scratch/bakeoff-third/hnswlib}"
PIN="$(cat "$HERE/PIN")"
[ -d "$DIR/.git" ] || git clone -q https://github.com/nmslib/hnswlib.git "$DIR"
git -C "$DIR" fetch -q origin "$PIN" 2>/dev/null || git -C "$DIR" fetch -q origin
git -C "$DIR" checkout -q "$PIN"
test "$(git -C "$DIR" rev-parse HEAD)" = "$PIN"
test -z "$(git -C "$DIR" status --porcelain --untracked-files=no)" || { echo "hnswlib tree has local modifications: $DIR" >&2; exit 1; }
echo "hnswlib at $PIN in $DIR"
