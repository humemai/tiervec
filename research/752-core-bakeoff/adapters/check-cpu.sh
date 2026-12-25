#!/usr/bin/env bash
# check-cpu.sh <bakeoff driver> <adapter.so>...: run by the build step of a kit, after the builds. On x86-64 every adapter given must be compiled for
# x86-64-v3 ("cpu_features": AVX2, and nothing above it such as AVX-VNNI or AVX-512), and a library that says what it chose at run time
# ("library_simd": FAISS, VSAG, RaBitQ-Library, tiervec) must have chosen an AVX form. Above v3 at run time is the library's own business.
# "cpu_features" is the adapter's own translation unit or crate; that FAISS and VSAG were built at the same level is checked by their
# Makefiles (CMakeCache.txt), and RaBitQ-Library is built by its Makefile. Every library's flags are in the build log.
# It is for the six candidates that are compared (tiervec, DiskANN3, Qdrant, FAISS, VSAG, RaBitQ-Library). The other adapters (hnswlib, usearch,
# ScaNN, NGT, SVS, Lance, jVector, Lucene) are not built at this level and report nothing: it refuses them.
set -euo pipefail
driver=$1; shift
[ "$(uname -m)" = x86_64 ] || exit 0
bad=0
for so in "$@"; do
    caps=$("$driver" caps --adapter "$so")
    cpu=$(grep -o '"cpu_features": *\[[^]]*\]' <<< "$caps" || true)
    lib=$(grep -o '"library_simd": *\[[^]]*\]' <<< "$caps" || true)
    echo "$so ${cpu:-no cpu_features} $lib"
    [[ $cpu == *'"avx2"'* ]] || { echo "REFUSED: $so was not compiled for AVX2" >&2; bad=1; }
    [[ $cpu != *'"avxvnni"'* && $cpu != *'"avx512'* ]] || { echo "REFUSED: $so was compiled above x86-64-v3" >&2; bad=1; }
    [[ -z $lib || $lib == *'"avx'* ]] || { echo "REFUSED: the library of $so chose no AVX form" >&2; bad=1; }
done
exit $bad
