#!/usr/bin/env bash
# Fetches ScaNN (Apache-2.0, https://github.com/google-research/google-research/tree/master/scann) at the commit in PIN, and the Bazel binary its build
# needs and the Clang it compiles with (both checked by SHA-256), into $SCANN_ROOT (default ~/build-scratch/bakeoff-third/scann). No root, nothing is copied into this repository.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${SCANN_ROOT:-$HOME/build-scratch/bakeoff-third/scann}"
source "$HERE/PIN"
mkdir -p "$ROOT/bin"
BAZEL="$ROOT/bin/bazel-$BAZEL_VERSION"
if [ ! -x "$BAZEL" ]; then
  curl -sSfL -o "$BAZEL.tmp" "https://github.com/bazelbuild/bazel/releases/download/$BAZEL_VERSION/bazel-$BAZEL_VERSION-linux-x86_64"
  echo "$BAZEL_SHA256_X86_64  $BAZEL.tmp" | sha256sum -c --quiet -
  chmod +x "$BAZEL.tmp"
  mv "$BAZEL.tmp" "$BAZEL"
fi
LLVM="$ROOT/llvm-$LLVM_VERSION"
if [ ! -x "$LLVM/bin/clang" ]; then
  # only the compiler and its own headers are unpacked (about 300 MB of the 1.6 GB archive)
  curl -sSfL -o "$ROOT/llvm.tar.xz" "https://github.com/llvm/llvm-project/releases/download/llvmorg-$LLVM_VERSION/LLVM-$LLVM_VERSION-Linux-X64.tar.xz"
  echo "$LLVM_SHA256_X86_64  $ROOT/llvm.tar.xz" | sha256sum -c --quiet -
  mkdir -p "$LLVM.tmp"
  tar -xJf "$ROOT/llvm.tar.xz" -C "$LLVM.tmp" --strip-components=1 --wildcards '*/bin/clang' '*/bin/clang-19' '*/bin/clang++' '*/lib/clang/19/*'
  mv "$LLVM.tmp" "$LLVM"
fi
SRC="$ROOT/google-research"
if [ ! -d "$SRC/.git" ]; then
  git init -q "$SRC"
  git -C "$SRC" remote add origin https://github.com/google-research/google-research.git
  git -C "$SRC" sparse-checkout set scann
fi
git -C "$SRC" cat-file -e "$SCANN_COMMIT^{commit}" 2>/dev/null || git -C "$SRC" fetch -q --depth 1 --filter=blob:none origin "$SCANN_COMMIT"
git -C "$SRC" checkout -q "$SCANN_COMMIT"
test "$(git -C "$SRC" rev-parse HEAD)" = "$SCANN_COMMIT"
test -z "$(git -C "$SRC" status --porcelain --untracked-files=no)" || { echo "ScaNN tree has local modifications: $SRC" >&2; exit 1; }
echo "ScaNN at $SCANN_COMMIT, bazel $BAZEL_VERSION and clang $LLVM_VERSION in $ROOT"
