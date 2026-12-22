#!/usr/bin/env bash
# The CLOSED part: Intel's prebuilt SVS library with LVQ and LeanVec (release v0.5.1, svs-shared-library-gcc14.tar.gz, about 160 MB), unpacked into
# $LVQ_ROOT (default ~/build-scratch/bakeoff-third/svs-lvq-full). It is binary only, under the Intel Simplified Software License (October 2022; the LICENSE file in
# the tarball): use and redistribution of the unmodified binary are allowed, no reverse engineering, no modification. A plain benchmark run is a use. It is
# downloaded here and never committed or copied into this repository, and no root is needed. Only for the separate setting `libbk_svs_lvq.so`.
set -euo pipefail
ROOT="${LVQ_ROOT:-$HOME/build-scratch/bakeoff-third/svs-lvq-full}"
SHA256="${LVQ_SHA256:-13a8d2748a313cb9d8f672ffdf8b83e77797f42f7ad0f2d0a89d16dbcda801f9}"
mkdir -p "$ROOT/dl"
f="$ROOT/dl/svs-shared-library-gcc14.tar.gz"
[ -s "$f" ] || curl -fL --retry 3 -o "$f" https://github.com/intel/ScalableVectorSearch/releases/download/v0.5.1/svs-shared-library-gcc14.tar.gz
[ -z "$SHA256" ] || echo "$SHA256  $f" | sha256sum -c -
tar xzf "$f" -C "$ROOT"
test -f "$ROOT/lib/libsvs_static_library.a" && test -f "$ROOT/LICENSE"
echo "unpacked into $ROOT; license: $(head -1 "$ROOT/LICENSE" | sed 's/^ *//')"
