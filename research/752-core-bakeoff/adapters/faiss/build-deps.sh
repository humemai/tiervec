#!/usr/bin/env bash
# Builds OpenBLAS (OpenMP, runtime CPU dispatch, no Fortran: LAPACK comes from OpenBLAS's C translation) and FAISS (static, AVX2, no GPU, no Python)
# under $FAISS_ROOT/install, without root. Needs g++, make, git and cmake (`uvx cmake` is used when `cmake` is not on PATH). BLAS is OpenBLAS, not MKL.
# Run fetch.sh first. JOBS (default 4) bounds the build jobs.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${FAISS_ROOT:-$HOME/build-scratch/bakeoff-third/faiss-adapter}"
JOBS="${JOBS:-4}"
source "$HERE/PIN"
for n in faiss:"$FAISS_COMMIT" openblas:"$OPENBLAS_COMMIT"; do
  test "$(git -C "$ROOT/${n%%:*}" rev-parse HEAD)" = "${n#*:}" || { echo "${n%%:*} is not at its pinned commit: run fetch.sh" >&2; exit 1; }
done
CMAKE=(cmake); command -v cmake >/dev/null || CMAKE=(uvx cmake)
INST="$ROOT/install"
OBF=(DYNAMIC_ARCH=1 USE_OPENMP=1 NO_FORTRAN=1 NO_STATIC=1 NUM_THREADS=64)
MARCH=""  # the same level for every candidate (humemai/tiervec#752); ARM keeps the default
if [ "$(uname -m)" = x86_64 ]; then MARCH=-march=x86-64-v3; OBF+=(TARGET=HASWELL); fi  # DYNAMIC_ARCH still chooses kernels at run time
echo "flags faiss library: Release (-O3), FAISS_OPT_LEVEL=avx2, CMAKE_CXX_FLAGS=$MARCH; openblas: ${OBF[*]}"
STAMP="$INST/openblas/COMMIT"  # which revision is installed: an older one is built again
if [ "$(cat "$STAMP" 2>/dev/null)" != "$OPENBLAS_COMMIT ${OBF[*]}" ]; then
  make -C "$ROOT/openblas" clean >/dev/null
  make -C "$ROOT/openblas" -j"$JOBS" "${OBF[@]}"
  make -C "$ROOT/openblas" "${OBF[@]}" PREFIX="$INST/openblas" install
  echo "$OPENBLAS_COMMIT ${OBF[*]}" > "$STAMP"
fi
OB="$INST/openblas/lib/libopenblas.so"
test -f "$OB"
# so that a failed build leaves no library of an earlier level for the Makefile to link
rm -f "$INST"/faiss/lib*/libfaiss_avx2.a
"${CMAKE[@]}" -S "$ROOT/faiss" -B "$ROOT/build" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$INST/faiss" \
  -DBUILD_SHARED_LIBS=OFF -DCMAKE_POSITION_INDEPENDENT_CODE=ON -DFAISS_OPT_LEVEL=avx2 -DCMAKE_CXX_FLAGS="$MARCH" -DCMAKE_C_FLAGS="$MARCH" -DFAISS_ENABLE_GPU=OFF -DFAISS_ENABLE_PYTHON=OFF \
  -DFAISS_ENABLE_MKL=OFF -DFAISS_ENABLE_EXTRAS=OFF -DBUILD_TESTING=OFF -DBLA_VENDOR=OpenBLAS \
  -DBLAS_LIBRARIES="$OB" -DLAPACK_LIBRARIES="$OB" -DCMAKE_PREFIX_PATH="$INST/openblas"
"${CMAKE[@]}" --build "$ROOT/build" --target faiss_avx2 -j"$JOBS"
# the static library and the headers by hand: `cmake --install` also asks for the generic (non-AVX2) target, which is not built
mkdir -p "$INST/faiss/lib" "$INST/faiss/include"
cp "$ROOT/build/faiss/libfaiss_avx2.a" "$INST/faiss/lib/"
(cd "$ROOT/faiss" && find faiss -name '*.h' -not -path 'faiss/gpu*' -not -path 'faiss/python*' -exec cp --parents {} "$INST/faiss/include/" \;)
echo "FAISS installed in $INST/faiss, OpenBLAS in $INST/openblas"
