#!/usr/bin/env bash
# Runs the pinned Bazel inside the fetched ScaNN tree: `bash bazel.sh <command> <flags and targets>`. Everything Bazel writes stays under $SCANN_ROOT
# (nothing in ~/.cache/bazel). --batch: no server stays behind, and its memory stays in the caller's cgroup.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="${SCANN_ROOT:-$HOME/build-scratch/bakeoff-third/scann}"
source "$HERE/PIN"
CMD="$1"; shift
# the module's Python toolchain rule looks for a program called `python`
ln -sfn "$(command -v python3)" "$ROOT/bin/python"
export PATH="$ROOT/bin:$PATH"
# ScaNN needs Clang (GCC does not compile its intrinsics code): the pinned one that fetch.sh unpacked
export CC="$ROOT/llvm-$LLVM_VERSION/bin/clang" BAZEL_DO_NOT_DETECT_CPP_TOOLCHAIN=0
cd "$ROOT/google-research/scann"
exec "$ROOT/bin/bazel-$BAZEL_VERSION" --batch --output_user_root="$ROOT/bazel" "$CMD" \
  -c opt --copt=-mavx2 --copt=-mfma --cxxopt=-std=c++17 --host_cxxopt=-std=c++17 --copt=-fsized-deallocation --copt=-w --host_copt=-w \
  --lockfile_mode=off --repo_env=CC="$CC" --jobs="${JOBS:-4}" --noshow_progress "$@"
