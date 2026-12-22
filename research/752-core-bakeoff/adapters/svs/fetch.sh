#!/usr/bin/env bash
# Fetches Intel SVS (Apache-2.0, https://github.com/intel/ScalableVectorSearch) at the release in PIN (v0.5.1) and the five header libraries that its CMake would fetch, each at the
# commit in PIN, into $SVS_ROOT (default ~/build-scratch/bakeoff-third/svs-src; the sources are in $SVS_ROOT/<name>). Nothing is copied into this repository.
# SVS patches toml++ (its own cmake/patches/tomlplusplus_v330.patch); the same patch is applied here. No root and no cmake are needed.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${SVS_ROOT:-$HOME/build-scratch/bakeoff-third/svs-src}"
mkdir -p "$ROOT"
while read -r name commit tag url; do
  case "$name" in ''|'#'*) continue ;; esac
  dir="$ROOT/$name"
  [ -d "$dir/.git" ] || git clone -q "$url" "$dir"
  git -C "$dir" fetch -q origin "$commit" 2>/dev/null || git -C "$dir" fetch -q --tags origin
  git -C "$dir" checkout -q -f "$commit"
  test "$(git -C "$dir" rev-parse HEAD)" = "$commit"
  echo "$name $tag at $commit"
done < "$HERE/PIN"
# the toml++ patch (the tree was just checked out clean, so it applies once)
git -C "$ROOT/tomlplusplus" apply --ignore-whitespace "$ROOT/svs/cmake/patches/tomlplusplus_v330.patch"
echo "toml++ patched; SVS_ROOT=$ROOT"
