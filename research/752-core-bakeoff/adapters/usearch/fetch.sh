#!/usr/bin/env bash
# Fetches usearch at the commit in PIN (the v2.26.6 release, Apache-2.0, https://github.com/unum-cloud/usearch) into $USEARCH_DIR, with its two
# pinned submodules (NumKong for the SIMD kernels, StringZilla), and builds NumKong as a shared library with run-time CPU dispatch. The source is
# never copied into this repository. cmake comes from `uvx cmake` when it is not installed (no root needed).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
DIR="${USEARCH_DIR:-$HOME/build-scratch/bakeoff-third/usearch}"
PIN="$(cat "$HERE/PIN")"
[ -d "$DIR/.git" ] || git clone -q https://github.com/unum-cloud/usearch.git "$DIR"
git -C "$DIR" fetch -q origin "$PIN" 2>/dev/null || git -C "$DIR" fetch -q origin
git -C "$DIR" checkout -q "$PIN"
test "$(git -C "$DIR" rev-parse HEAD)" = "$PIN"
git -C "$DIR" submodule update -q --init --recursive
test -z "$(git -C "$DIR" status --porcelain --untracked-files=no)" || { echo "usearch tree has local modifications: $DIR" >&2; exit 1; }
if command -v cmake >/dev/null 2>&1; then CMAKE=(cmake); else CMAKE=(uvx cmake==3.31.6); fi
mkdir -p "$DIR/nkbuild"
"${CMAKE[@]}" -S "$DIR/numkong" -B "$DIR/nkbuild" -DCMAKE_BUILD_TYPE=Release -DNK_BUILD_SHARED=ON -DNK_BUILD_TEST=OFF -DNK_BUILD_BENCH=OFF >"$DIR/nkbuild/cmake.log" 2>&1
"${CMAKE[@]}" --build "$DIR/nkbuild" -j"${JOBS:-4}" >"$DIR/nkbuild/build.log" 2>&1
test -f "$DIR/nkbuild/libnumkong.so"
echo "usearch at $PIN in $DIR (numkong: $(git -C "$DIR/numkong" rev-parse --short HEAD))"
