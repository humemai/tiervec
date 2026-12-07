#!/usr/bin/env bash
# Build the Rust twin of the ladder's native code (README, "Rust smoke: rule T22"); mirrors build.sh. Queue lines ownvec-rust-test and ownvec-rust-smoke.
#  1. libladder_rs_vec.so (default features: AVX2 + FMA kernels behind runtime detection) and libladder_rs_scalar.so (--features scalar: no intrinsics
#     compiled in), from src/ladder/rust, written beside the C libraries in $BASE/native. cargo build --release, NO target-cpu=native (RUSTFLAGS is
#     unset and a cargo config that sets target-cpu is refused), no dependencies (--offline). The flavors are verified in the object code with objdump
#     (vec library: vfmadd present; scalar library: no ymm register) and the exported symbols with nm -D, not assumed from the flags.
#  2. the Java launcher and test of src/ladder-rs (LadderRs, RustSmokeTest) into $BASE/classes-rs, against the classes build.sh wrote. They live OUTSIDE
#     src/ladder on purpose: build.sh compiles every .java under src/ladder, and the queued ladder lines must keep compiling exactly the same set.
# Needs build.sh to have run first (classes, C libraries). Exit status nonzero on any failure; exit 3 when cargo is missing (nothing is built).
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
SRC="$(cd "$HERE/.." && pwd)"
JDK25=~/build-scratch/exact-scan-micro-20261106/jdk25
BASE=~/build-scratch/own-vector-20261107/ladder
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP="$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar"
CARGO="$HOME/.cargo/bin/cargo"   # full path on purpose: the rustup install did not touch PATH (rustc 1.99.1, cargo 1.99.1, installed 2026-11-08)
[ -x "$CARGO" ] || { echo "NO CARGO at $CARGO: the toolchain is not installed (install-rust.sh, after the user approved the download)"; exit 3; }
export PATH="$(dirname "$CARGO"):$PATH"
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS
d="$HERE/rust"
while :; do
  for f in "$d/.cargo/config.toml" "$d/.cargo/config"; do
    if [ -f "$f" ] && grep -q 'target-cpu' "$f"; then echo "REFUSING: $f sets target-cpu (this build must be baseline x86-64 plus runtime detection)"; exit 1; fi
  done
  [ "$d" = / ] && break
  d="$(dirname "$d")"
done
for f in "$HOME/.cargo/config.toml" "$HOME/.cargo/config"; do
  if [ -f "$f" ] && grep -q 'target-cpu' "$f"; then echo "REFUSING: $f sets target-cpu"; exit 1; fi
done
mkdir -p "$BASE/native" || exit 1
cd "$HERE/rust" || exit 1
echo "cargo: $("$CARGO" --version 2>&1); rustc: $(rustc --version 2>&1)"

V="$BASE/native/libladder_rs_vec.so"
S="$BASE/native/libladder_rs_scalar.so"
timeout 900 "$CARGO" build --release --offline --target-dir "$BASE/rust-target-vec" || { echo "CARGO BUILD FAILED (vec)"; exit 1; }
cp "$BASE/rust-target-vec/release/libladder_rs.so" "$V.new" && mv "$V.new" "$V" || { echo "COPY FAILED (vec)"; exit 1; }
timeout 900 "$CARGO" build --release --offline --features scalar --target-dir "$BASE/rust-target-scalar" || { echo "CARGO BUILD FAILED (scalar)"; exit 1; }
cp "$BASE/rust-target-scalar/release/libladder_rs.so" "$S.new" && mv "$S.new" "$S" || { echo "COPY FAILED (scalar)"; exit 1; }

if command -v objdump > /dev/null 2>&1; then
  fma=$(objdump -d "$V" | grep -c 'vfmadd')
  ymm=$(objdump -d "$S" | grep -c 'ymm')
  echo "objdump: Rust vec library vfmadd instructions: $fma; Rust scalar library ymm references: $ymm"
  [ "$fma" -gt 0 ] || { echo "RUST VEC LIBRARY HAS NO FMA: wrong flavor"; exit 1; }
  [ "$ymm" -eq 0 ] || { echo "RUST SCALAR LIBRARY USES YMM: not a scalar twin"; exit 1; }
else
  echo "objdump missing: flavor check skipped"
fi
if command -v nm > /dev/null 2>&1; then
  for lib in "$V" "$S"; do
    syms="$(nm -D --defined-only "$lib")"
    for sym in lad_flavor_code lad_noop0 lad_empty_pair lad_empty_batch lad_l2_pair lad_dot_pair lad_l2_batch lad_dot_batch lad_ctx_new lad_ctx_free lad_search lad_rust_marker; do
      grep -qw "$sym" <<< "$syms" || { echo "MISSING SYMBOL $sym in $lib"; exit 1; }
    done
  done
  echo "nm: all 12 symbols exported by both Rust libraries"
else
  echo "nm missing: symbol check skipped"
fi

CLS="$BASE/classes"
for c in LadNative Ladder LadderTest LadGraph; do
  [ -f "$CLS/com/humemai/vec/$c.class" ] || { echo "MISSING class $c in $CLS: run build.sh first"; exit 1; }
done
OUT="$BASE/classes-rs"
rm -rf "$OUT"; mkdir -p "$OUT" || exit 1
timeout 600 "$JDK25/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CLS:$CP" -d "$OUT" "$SRC/ladder-rs/LadderRs.java" "$SRC/ladder-rs/RustSmokeTest.java" || { echo "JAVAC FAILED (ladder-rs)"; exit 1; }
for c in LadderRs RustSmokeTest; do
  [ -f "$OUT/com/humemai/vec/$c.class" ] || { echo "MISSING class $c in $OUT"; exit 1; }
done
echo "built Rust libraries in $BASE/native and $OUT"
exit 0
