#!/usr/bin/env bash
# Builds libvsag.so under $VSAG_ROOT/build, without root. Needs g++, make, git, patch and network (vsag's CMake downloads its dependencies at
# the versions and hashes written in its own extern/*.cmake, and builds OpenBLAS from source without Fortran). cmake is `uvx cmake==3.31.6` when it is not on PATH.
# Intel MKL and libaio are off (neither is needed for the in-memory index). Run fetch.sh first. JOBS (default 4) bounds the build jobs.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${VSAG_ROOT:-$HOME/build-scratch/bakeoff-third/vsag-adapter}"
JOBS="${JOBS:-4}"
source "$HERE/PIN"
test "$(git -C "$ROOT/vsag" rev-parse HEAD)" = "$VSAG_COMMIT" || { echo "vsag is not at its pinned commit: run fetch.sh" >&2; exit 1; }
CMAKE=(cmake); command -v cmake >/dev/null || CMAKE=(uvx cmake==3.31.6)
"${CMAKE[@]}" -S "$ROOT/vsag" -B "$ROOT/build" -DCMAKE_BUILD_TYPE=Release -DENABLE_INTEL_MKL=OFF -DENABLE_LIBAIO=OFF -DENABLE_WERROR=OFF \
  -DENABLE_TESTS=OFF -DENABLE_TOOLS=OFF -DENABLE_EXAMPLES=OFF -DENABLE_PYBINDS=OFF -DVSAG_USE_SYSTEM_OPENBLAS=OFF
"${CMAKE[@]}" --build "$ROOT/build" --target vsag -j"$JOBS"
echo "libvsag.so built under $ROOT/build"
