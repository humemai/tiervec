#!/usr/bin/env bash
# Fetches RaBitQ-Library (Apache-2.0, https://github.com/VectorDB-NTU/RaBitQ-Library) at the commit in PIN into $RABITQ_ROOT/src (default
# ~/build-scratch/streaming-bench-third/rabitq). The source is never copied into this repository.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${RABITQ_ROOT:-$HOME/build-scratch/streaming-bench-third/rabitq}"
source "$HERE/PIN"
mkdir -p "$ROOT"
DIR="$ROOT/src"
[ -d "$DIR/.git" ] || git clone -q https://github.com/VectorDB-NTU/RaBitQ-Library.git "$DIR"
git -C "$DIR" fetch -q --tags origin
git -C "$DIR" checkout -q "$RABITQ_COMMIT"
test "$(git -C "$DIR" rev-parse HEAD)" = "$RABITQ_COMMIT"
test -z "$(git -C "$DIR" status --porcelain --untracked-files=no)" || { echo "RaBitQ-Library tree has local modifications: $DIR" >&2; exit 1; }
echo "RaBitQ-Library $RABITQ_TAG at $RABITQ_COMMIT in $DIR"
