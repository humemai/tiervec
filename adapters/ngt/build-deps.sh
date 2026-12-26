#!/usr/bin/env bash
# Builds NGT's static library under $NGT_ROOT/build, without root: the graph and tree index only (NGT_QBG_DISABLED, so no BLAS and no LAPACK; QG and QBG are not used).
# -march=x86-64-v3, the level of every candidate. cmake is `uvx cmake==3.31.6` when it is not on PATH. Run fetch.sh first. JOBS (default 4) bounds the build jobs.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${NGT_ROOT:-$HOME/build-scratch/bakeoff-third/ngt-adapter}"
JOBS="${JOBS:-4}"
source "$HERE/PIN"
test "$(git -C "$ROOT/NGT" rev-parse HEAD)" = "$NGT_COMMIT" || { echo "NGT is not at its pinned commit: run fetch.sh" >&2; exit 1; }
CMAKE=(cmake); command -v cmake >/dev/null || CMAKE=(uvx cmake==3.31.6)
"${CMAKE[@]}" -S "$ROOT/NGT" -B "$ROOT/build" -DCMAKE_BUILD_TYPE=Release -DNGT_QBG_DISABLED=ON -DNGT_MARCH_NATIVE_DISABLED=ON -DCMAKE_CXX_FLAGS=-march=x86-64-v3 -DCMAKE_C_FLAGS=-march=x86-64-v3
"${CMAKE[@]}" --build "$ROOT/build" --target ngtstatic -j"$JOBS"
echo "libngt.a built under $ROOT/build"
