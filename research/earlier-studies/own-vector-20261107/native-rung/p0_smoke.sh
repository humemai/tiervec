#!/usr/bin/env bash
# p0_smoke.sh SHA|REF: prerequisite P0 of the native rung (PREREGISTRATION.md, "Tiervec native rung"): does the Vector API compile to SIMD in a native image on THIS laptop with THIS GraalVM (Community, local),
# before any rung number is read? It uses the repo's own NativeSmoke program from the pinned sources (the program the tiervec CI builds) and the CI flags exactly, with the resource flags -J-Xmx5g -H:NumberOfThreads=2:
#   vector image  native-image -cp classes:resources --no-fallback --add-modules jdk.incubator.vector -H:+VectorAPISupport  ... NativeSmoke   run: native-vector   (the CI vector job)
#   scalar image  native-image -cp classes --no-fallback ... NativeSmoke                                                      run: native          (the CI scalar job)
#   engine-like   as the vector image without -H:+VectorAPISupport (the module added, builder default: native/pom.xml of the engine); run: native-vector, INFORMATIONAL (its checks may fail, the rc and the SPEED lines are kept)
#   JVM controls  jvm-vector (with the module) and jvm (without), on the same classes
# The verdict (P0-VERDICT.txt, rule of the section): SPEED line "dot 768 dims", R = scalar twin / Kernels.dot (higher = the kernel is faster than its scalar twin). simd=yes when native-vector ended OK and R(native-vector) >= 2.0
# and >= 0.5 x R(jvm-vector) of the same job; simd=no when native-vector failed or R(native-vector) < 1.5; else simd=unclear. The same figures for the engine-like image are printed, no verdict.
# Also records `native-image --expert-options-all` lines about VectorAPISupport (the builder default of this GraalVM). Output: $B/native-rung-p0-<SHA12>-gv<GV>-<time>/ (a new directory each run). Pinned to cores 8-11 like every job.
# This script runs nothing at all until it is started by the queue (the queue guard denies javac and java in a session shell).
set -euo pipefail
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
G=${GRAALVM_HOME:-~/build-scratch/graalvm-dl-25.4.4.1.1/graalvm-community-25.4.4.1.1+1.1}
REPO=${TIERVEC_REPO:-~/repos/humemai/tiervec}
B=${NATIVE_RUNG_BASE:-~/build-scratch/own-vector-20261107}
PIN=8-11
[ $# -eq 1 ] || { echo "usage: p0_smoke.sh SHA|REF" >&2; exit 2; }
GV=$(sed -n 's/^GRAALVM_VERSION="\(.*\)"$/\1/p' "$G/release")
FULL=$(git -C "$REPO" rev-parse --verify --quiet "${1}^{commit}") || { echo "p0_smoke.sh: '$1' is not a commit of $REPO" >&2; exit 2; }
OUT=$B/native-rung-p0-${FULL:0:12}-gv$GV-$(date +%Y%m%d%H%M%S)
[ ! -e "$OUT" ] || { echo "p0_smoke.sh: $OUT exists" >&2; exit 2; }
mkdir -p "$OUT/src" "$OUT/classes"
[ "$(taskset -c "$PIN" nproc)" = 4 ] || { echo "p0_smoke.sh: a process pinned to $PIN does not see exactly 4 cpus" >&2; exit 4; }
echo "p0_smoke.sh: start $(date -Is) sha=$FULL graalvm=$GV out=$OUT"
git -C "$REPO" archive --format=tar "$FULL" src/main/java src/smoke/java src/main/resources | tar -x -C "$OUT/src"
( cd "$OUT/src" && find src/main/java src/smoke/java -name '*.java' | LC_ALL=C sort > "$OUT/sources.list" )
[ -s "$OUT/src/src/smoke/java/com/humemai/vec/NativeSmoke.java" ] || { echo "p0_smoke.sh: $FULL has no src/smoke/java/com/humemai/vec/NativeSmoke.java" >&2; exit 1; }
CL=$OUT/classes; RES=$OUT/src/src/main/resources
( cd "$OUT/src" && systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 900 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -d "$CL" @"$OUT/sources.list" )
[ -s "$CL/com/humemai/vec/NativeSmoke.class" ] || { echo "p0_smoke.sh: compile failed" >&2; exit 1; }
{ echo "sha: $FULL"; echo "graalvm: $GV"; "$G/bin/native-image" --version 2>&1 | head -3; echo "--- expert options about the Vector API"; "$G/bin/native-image" --expert-options-all 2>&1 | grep -a -i 'VectorAPISupport' || echo "(no VectorAPISupport line)"; } > "$OUT/P0-toolchain.txt" 2>&1 || true
cat "$OUT/P0-toolchain.txt"
export JAVA_HOME=$G PATH=$G/bin:$PATH
MAIN=com.humemai.vec.NativeSmoke
runjvm() { # runjvm MODE [java flags]: the JVM control run, pinned, 600 s
  local mode=$1; shift
  taskset -c "$PIN" timeout 600 "$JDK/bin/java" -Xmx1g "$@" -cp "$CL" "$MAIN" "$mode" > "$OUT/$mode.log" 2>&1 || echo "p0_smoke.sh: JVM run $mode exited $?" >&2
}
buildimg() { # buildimg NAME CP FLAGS...: one image, the builder log in build-NAME.log; a failure of the vector or the scalar image stops the job, the engine-like image only warns
  local name=$1 cp=$2; shift 2
  local t0 t1
  t0=$(date +%s)
  if ( systemd-run --user --scope -p MemoryMax=6G -p MemorySwapMax=0 timeout 900 "$G/bin/native-image" -cp "$cp" --no-fallback "$@" -J-Xmx5g -H:NumberOfThreads=2 -o "$OUT/smoke-$name" "$MAIN" ) > "$OUT/build-$name.log" 2>&1; then
    t1=$(date +%s); echo "built $name in $((t1 - t0)) s: $(stat -c %s "$OUT/smoke-$name") bytes"
  else
    tail -20 "$OUT/build-$name.log" >&2; echo "p0_smoke.sh: the image $name failed to build" >&2; return 1
  fi
}
runimg() { # runimg NAME MODE: run an image, pinned, 600 s; the exit code is kept in NAME.rc
  local rc=0
  taskset -c "$PIN" timeout 600 "$OUT/smoke-$1" "$2" > "$OUT/$1-$2.log" 2>&1 || rc=$?
  echo "$rc" > "$OUT/$1.rc"
}
runjvm jvm-vector --add-modules jdk.incubator.vector
runjvm jvm
buildimg vector "$CL:$RES" --add-modules jdk.incubator.vector -H:+VectorAPISupport
runimg vector native-vector
buildimg scalar "$CL"
runimg scalar native
buildimg engine "$CL:$RES" --add-modules jdk.incubator.vector || true
if [ -x "$OUT/smoke-engine" ]; then runimg engine native-vector; else echo 1 > "$OUT/engine.rc"; fi
ratio() { { sed -n 's/.*dot 768 dims.*scalar twin \/ Kernels\.dot \([0-9.][0-9.]*\), VECTOR.*/\1/p' "$1" 2>/dev/null || true; } | head -1; }
RJ=$(ratio "$OUT/jvm-vector.log"); RV=$(ratio "$OUT/vector-native-vector.log"); RS=$(ratio "$OUT/scalar-native.log"); RE=$(ratio "$OUT/engine-native-vector.log" 2>/dev/null || true)
OKV=no; grep -q '^NATIVE-SMOKE OK (native-vector)' "$OUT/vector-native-vector.log" && OKV=yes
OKS=no; grep -q '^NATIVE-SMOKE OK (native)' "$OUT/scalar-native.log" && OKS=yes
OKJ=no; grep -q '^NATIVE-SMOKE OK (jvm-vector)' "$OUT/jvm-vector.log" && OKJ=yes
OKE=no; [ -f "$OUT/engine-native-vector.log" ] && grep -q '^NATIVE-SMOKE OK (native-vector)' "$OUT/engine-native-vector.log" && OKE=yes
VERDICT=$(awk -v rv="${RV:-0}" -v rj="${RJ:-0}" -v ok="$OKV" 'BEGIN { if (ok != "yes" || rv + 0 < 1.5) print "no"; else if (rv + 0 >= 2.0 && rv + 0 >= 0.5 * (rj + 0)) print "yes"; else print "unclear" }')
{
  echo "P0 sha=$FULL graalvm=$GV"
  echo "NATIVE-SMOKE OK: jvm-vector=$OKJ native-vector(vector image)=$OKV native(scalar image)=$OKS native-vector(engine-like image, informational)=$OKE"
  echo "R = scalar twin / Kernels.dot at 768 dims: jvm-vector=${RJ:-none} vector image=${RV:-none} scalar image=${RS:-none} engine-like image=${RE:-none}"
  echo "P0 VERDICT: simd=$VERDICT"
} | tee "$OUT/P0-VERDICT.txt"
grep -h '^SPEED' "$OUT"/jvm-vector.log "$OUT"/vector-native-vector.log "$OUT"/scalar-native.log "$OUT"/engine-native-vector.log 2>/dev/null | cut -c1-230 || true
[ -n "${RV:-}" ] && [ -n "${RJ:-}" ] && [ "$OKS" = yes ] || { echo "p0_smoke.sh: a mandatory run left no SPEED line or the scalar image failed its checks (see $OUT)" >&2; exit 1; }
echo "p0_smoke.sh: done $(date -Is); read $OUT/P0-VERDICT.txt first, then the SPEED lines"
