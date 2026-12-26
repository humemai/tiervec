#!/usr/bin/env bash
# Fetches FAISS (MIT, https://github.com/facebookresearch/faiss) and OpenBLAS (BSD-3-Clause, https://github.com/OpenMathLib/OpenBLAS) at the
# commits in PIN into $FAISS_ROOT (default ~/build-scratch/streaming-bench-third/faiss-adapter). Sources are never copied into this repository.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${FAISS_ROOT:-$HOME/build-scratch/streaming-bench-third/faiss-adapter}"
source "$HERE/PIN"
mkdir -p "$ROOT"
get() { # name url tag commit
  local dir="$ROOT/$1"
  [ -d "$dir/.git" ] || git clone -q "$2" "$dir"
  git -C "$dir" fetch -q --tags origin
  git -C "$dir" checkout -q "$4"
  test "$(git -C "$dir" rev-parse HEAD)" = "$4"
  test -z "$(git -C "$dir" status --porcelain --untracked-files=no)" || { echo "$1 tree has local modifications: $dir" >&2; exit 1; }
  echo "$1 $3 at $4 in $dir"
}
get faiss https://github.com/facebookresearch/faiss.git "$FAISS_TAG" "$FAISS_COMMIT"
get openblas https://github.com/OpenMathLib/OpenBLAS.git "$OPENBLAS_TAG" "$OPENBLAS_COMMIT"
