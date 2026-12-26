#!/usr/bin/env bash
# Fetches vsag (Apache-2.0, https://github.com/antgroup/vsag) at the commit in PIN into $VSAG_ROOT/vsag (default ~/build-scratch/streaming-bench-third/vsag-adapter). The source is never copied into this repository.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${VSAG_ROOT:-$HOME/build-scratch/streaming-bench-third/vsag-adapter}"
source "$HERE/PIN"
mkdir -p "$ROOT"
dir="$ROOT/vsag"
[ -d "$dir/.git" ] || git clone -q https://github.com/antgroup/vsag.git "$dir"
git -C "$dir" fetch -q --tags origin
git -C "$dir" checkout -q "$VSAG_COMMIT"
test "$(git -C "$dir" rev-parse HEAD)" = "$VSAG_COMMIT"
test -z "$(git -C "$dir" status --porcelain --untracked-files=no)" || { echo "vsag tree has local modifications: $dir" >&2; exit 1; }
echo "vsag $VSAG_TAG at $VSAG_COMMIT in $dir"
