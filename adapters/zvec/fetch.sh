#!/usr/bin/env bash
# Fetches zvec (Apache-2.0, https://github.com/alibaba/zvec, v0.9.0) at the commit in PIN, with its submodules, into $ZVEC_ROOT/zvec.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${ZVEC_ROOT:-$HOME/build-scratch/bakeoff-third/zvec}"
PIN="$(cat "$HERE/PIN")"
dir="$ROOT/zvec"
[ -d "$dir/.git" ] || { mkdir -p "$dir" && git -C "$dir" init -q && git -C "$dir" remote add origin https://github.com/alibaba/zvec.git; }
git -C "$dir" cat-file -e "$PIN^{commit}" 2> /dev/null || git -C "$dir" fetch -q --depth 1 origin "$PIN"
[ "$(git -C "$dir" rev-parse -q --verify HEAD || true)" = "$PIN" ] || git -C "$dir" checkout -q "$PIN"
# the build patches some submodules in place, so they are only initialized once, never reset
[ -f "$ROOT/submodules-$PIN" ] || { git -C "$dir" submodule update -q --init --recursive --depth 1 && touch "$ROOT/submodules-$PIN"; }
test "$(git -C "$dir" rev-parse HEAD)" = "$PIN"
echo "zvec at $PIN in $dir"
