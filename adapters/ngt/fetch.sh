#!/usr/bin/env bash
# Fetches NGT (Apache-2.0, https://github.com/NGT-labs/NGT) at the commit in PIN into $NGT_ROOT/NGT (default ~/build-scratch/bakeoff-third/ngt-adapter). The source is never copied into this repository.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${NGT_ROOT:-$HOME/build-scratch/bakeoff-third/ngt-adapter}"
source "$HERE/PIN"
mkdir -p "$ROOT"
dir="$ROOT/NGT"
[ -d "$dir/.git" ] || git clone -q https://github.com/NGT-labs/NGT.git "$dir"
git -C "$dir" fetch -q --tags origin
git -C "$dir" checkout -q "$NGT_COMMIT"
test "$(git -C "$dir" rev-parse HEAD)" = "$NGT_COMMIT"
test -z "$(git -C "$dir" status --porcelain --untracked-files=no)" || { echo "NGT tree has local modifications: $dir" >&2; exit 1; }
echo "NGT $NGT_TAG at $NGT_COMMIT in $dir"
