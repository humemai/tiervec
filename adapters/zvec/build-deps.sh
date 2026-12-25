#!/usr/bin/env bash
# Builds zvec's C library (libzvec_c_api.so, with its bundled dependencies, all from source) under $ZVEC_ROOT/build, without root.
# Release, -march=x86-64-v3 (AUTO_DETECT_ARCH off, so nothing is built for the host CPU). -include cstdint: the bundled RocksDB 8.1.1 does not
# include <cstdint> itself and does not compile with GCC 15 without it. Run fetch.sh first. JOBS (default 4) bounds the jobs.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${ZVEC_ROOT:-$HOME/build-scratch/bakeoff-third/zvec}"
JOBS="${JOBS:-4}"
test "$(git -C "$ROOT/zvec" rev-parse HEAD)" = "$(cat "$HERE/PIN")" || { echo "zvec is not at its pinned commit: run fetch.sh" >&2; exit 1; }
CMAKE=(uvx cmake==3.31.6)
export CMAKE_BUILD_PARALLEL_LEVEL="$JOBS"
"${CMAKE[@]}" -S "$ROOT/zvec" -B "$ROOT/build" -DCMAKE_BUILD_TYPE=Release -DBUILD_C_BINDINGS=ON -DBUILD_PYTHON_BINDINGS=OFF -DBUILD_TOOLS=OFF \
    -DAUTO_DETECT_ARCH=OFF -DCMAKE_C_FLAGS=-march=x86-64-v3 "-DCMAKE_CXX_FLAGS=-march=x86-64-v3 -include cstdint"
"${CMAKE[@]}" --build "$ROOT/build" --target zvec_c_api -j"$JOBS"
echo "libzvec_c_api.so built under $ROOT/build/lib"
