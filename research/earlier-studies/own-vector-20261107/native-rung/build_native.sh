#!/usr/bin/env bash
# build_native.sh SHA|REF: the native rung build (rules T50 to T57 of PREREGISTRATION.md, "Tiervec native rung"). Compiles NBench against the tiervec REPOSITORY sources at a pinned commit and builds three images.
#   SHA|REF   required (no default: the study names its source). The full SHA and SHA12 are resolved from the clone ($TIERVEC_REPO, default ~/repos/humemai/tiervec; read only, `git archive`, no fetch).
# Output: $NATIVE_RUNG_BASE/native-rung-<SHA12>-gv<GRAALVM_VERSION><NATIVE_RUNG_SUFFIX>/ (base default ~/build-scratch/own-vector-20261107; one directory per SHA and per GraalVM version, IMMUTABLE:
#   the script refuses when the directory exists and builds in a hidden temp directory that is renamed into place only after every step succeeded) holding
#   classes/            NBench + the repo's src/main/java compiled by javac of $JDK (JDK 25, --add-modules jdk.incubator.vector); the JVM arms and the image arms use THESE classes (decision 4)
#   nbench-vec          N-V:  native-image -cp classes:<staged src/main/resources> --no-fallback --add-modules jdk.incubator.vector -H:+VectorAPISupport      (the CI line of the vector job)
#   nbench-scalar       N-S:  native-image -cp classes --no-fallback                                                                                        (the CI line of the scalar job)
#   nbench-engine       N-E:  as N-V without the explicit -H:+VectorAPISupport: the module added and the builder default, which is what native/pom.xml of the engine passes today (--add-modules=jdk.incubator.vector only)
#   BUILD-RECORD.txt    SHA, dates, javac and native-image versions, GraalVM release file, flags, build seconds, binary bytes and sha256 per image, sha256 of every compiled source, log paths
#   build-<v>.log       the builder output of each image (checked: no fallback image)
# Resource flags added to every image build, not code generation: -J-Xmx5g -H:NumberOfThreads=2 (as native-image-smoke/build.sh); EXTRA_NI_FLAGS (default empty) is appended and recorded.
# Every image build and the compile run under systemd-run --user --scope -p MemoryMax=6G (3G for javac) -p MemorySwapMax=0 timeout 900, as the harness builds and native-image-smoke/run_all.sh do.
# env: TIERVEC_REPO, NATIVE_RUNG_BASE, NATIVE_RUNG_SUFFIX (must be empty or start with -), GRAALVM_HOME, JDK, EXTRA_NI_FLAGS, NATIVE_RUNG_DRYRUN=1 (stage, record and stop: no compiler, no builder; checks the staging).
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
G=${GRAALVM_HOME:-~/build-scratch/graalvm-dl-25.4.4.1.1/graalvm-community-25.4.4.1.1+1.1}
REPO=${TIERVEC_REPO:-~/repos/humemai/tiervec}
B=${NATIVE_RUNG_BASE:-~/build-scratch/own-vector-20261107}
SUFFIX=${NATIVE_RUNG_SUFFIX:-}
EXTRA=${EXTRA_NI_FLAGS:-}
DRY=${NATIVE_RUNG_DRYRUN:-0}
[ $# -eq 1 ] || { echo "usage: build_native.sh SHA|REF" >&2; exit 2; }
case "$SUFFIX" in ''|-[A-Za-z0-9._-]*) ;; *) echo "build_native.sh: NATIVE_RUNG_SUFFIX must be empty or start with - and use letters, digits . _ -" >&2; exit 2;; esac
[ -x "$G/bin/native-image" ] || { echo "build_native.sh: no native-image in $G/bin" >&2; exit 2; }
[ -x "$JDK/bin/javac" ] || { echo "build_native.sh: no javac in $JDK/bin" >&2; exit 2; }
GV=$(sed -n 's/^GRAALVM_VERSION="\(.*\)"$/\1/p' "$G/release")
[ -n "$GV" ] || { echo "build_native.sh: no GRAALVM_VERSION in $G/release" >&2; exit 2; }
FULL=$(git -C "$REPO" rev-parse --verify --quiet "${1}^{commit}") || { echo "build_native.sh: '$1' is not a commit of $REPO" >&2; exit 2; }
SHA12=${FULL:0:12}
NAME=native-rung-$SHA12-gv$GV$SUFFIX
DIR=$B/$NAME
[ ! -e "$DIR" ] || { echo "build_native.sh: $DIR exists; one directory per SHA and GraalVM version, immutable. Use it (NATIVE_RUNG=$SHA12-gv$GV$SUFFIX) or choose another NATIVE_RUNG_SUFFIX." >&2; exit 2; }
mkdir -p "$B"
TMP=$B/.$NAME.tmp-$$
[ ! -e "$TMP" ] || { echo "build_native.sh: $TMP exists" >&2; exit 2; }
ok=0
cleanup() { if [ "$ok" != 1 ] && [ -d "$TMP" ]; then case "$TMP" in "$B"/.native-rung-*.tmp-*) rm -rf -- "$TMP";; esac; fi; }
trap cleanup EXIT
mkdir -p "$TMP/tiervec" "$TMP/nbench" "$TMP/classes"
echo "build_native.sh: start $(date -Is) sha=$FULL graalvm=$GV target=$DIR dry=$DRY"
# 1. the repo sources and resources at the SHA, from the object database (read only)
git -C "$REPO" archive --format=tar "$FULL" src/main/java src/main/resources | tar -x -C "$TMP/tiervec"
LIB=$TMP/tiervec/src/main/java/com/humemai/vec
{ [ -s "$LIB/TieredIndex.java" ] && [ -s "$LIB/NKernels.java" ] && [ -s "$TMP/tiervec/src/main/resources/META-INF/native-image/com.humemai/tiervec/native-image.properties" ]; } || { echo "build_native.sh: $FULL lacks TieredIndex.java, NKernels.java or the native-image.properties file" >&2; exit 1; }
mkdir -p "$TMP/nbench/com/humemai/vec"
cp "$HERE/src/com/humemai/vec/NBench.java" "$TMP/nbench/com/humemai/vec/NBench.java"
( cd "$TMP" && { find nbench -name '*.java'; find tiervec/src/main/java -name '*.java'; } | LC_ALL=C sort > sources.list )
NSRC=$(wc -l < "$TMP/sources.list")
[ "$NSRC" -gt 20 ] || { echo "build_native.sh: only $NSRC sources listed" >&2; exit 1; }
RES=-J-Xmx5g\ -H:NumberOfThreads=2
[ -z "$EXTRA" ] || RES="$RES $EXTRA"
if [ "$DRY" = 1 ]; then JV="DRYRUN"; NV="DRYRUN"; else JV=$("$JDK/bin/javac" -version 2>&1 | head -1); NV=$("$G/bin/native-image" --version 2>&1 | head -3 | tr '\n' ' '); fi
{
  echo "tiervec_sha: $FULL"
  echo "tiervec_sha12: $SHA12"
  echo "tiervec_commit: $(git -C "$REPO" log -1 --format='%cI %s' "$FULL")"
  echo "built: $(date -Is)"
  echo "javac: $JV"
  echo "jdk: $JDK"
  echo "graalvm_home: $G"
  echo "graalvm_version: $GV"
  echo "graalvm_java_runtime: $(sed -n 's/^JAVA_RUNTIME_VERSION="\(.*\)"$/\1/p' "$G/release")"
  echo "native_image_version: $NV"
  echo "resource_flags: $RES"
  echo "nbench_sha256: $(sha256sum "$HERE/src/com/humemai/vec/NBench.java" | cut -d' ' -f1)"
  echo "sources: $NSRC"
  echo "sources_sha256: $(cd "$TMP" && xargs sha256sum < sources.list | sha256sum | cut -d' ' -f1)"
  echo "classes: $DIR/classes"
  echo "--- sha256 of every compiled source (path relative to the build directory)"
  ( cd "$TMP" && xargs sha256sum < sources.list )
} > "$TMP/BUILD-RECORD.txt"
if [ "$DRY" = 1 ]; then
  echo "build_native.sh: DRYRUN, no compiler and no builder run ($NSRC sources staged, record written; the temp directory is removed on exit)"
  head -14 "$TMP/BUILD-RECORD.txt" | cut -c1-200
  exit 0
fi
# 2. compile
( cd "$TMP" && systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 900 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -d "$TMP/classes" @sources.list )
for c in NBench TieredIndex NKernels Kernels; do [ -s "$TMP/classes/com/humemai/vec/$c.class" ] || { echo "build_native.sh: $c.class missing after the compile" >&2; exit 1; }; done
echo "COMPILE ok -> $TMP/classes (javac $JV)"
# 3. the three images
export JAVA_HOME=$G PATH=$G/bin:$PATH
RESDIR=$TMP/tiervec/src/main/resources
MAIN=com.humemai.vec.NBench
build_image() { # build_image NAME FLAGS-AFTER-CP CLASSPATH
  local name=$1 flags=$2 cp=$3 t0 t1 secs bytes sha log=$TMP/build-$1.log
  t0=$(date +%s%N)
  # shellcheck disable=SC2086
  ( cd "$TMP" && systemd-run --user --scope -p MemoryMax=6G -p MemorySwapMax=0 timeout 900 "$G/bin/native-image" -cp "$cp" --no-fallback $flags $RES -o "$TMP/nbench-$name" "$MAIN" ) > "$log" 2>&1 || { tail -30 "$log" >&2; echo "build_native.sh: the image $name failed, log $log" >&2; exit 1; }
  t1=$(date +%s%N)
  secs=$(awk -v a="$t0" -v b="$t1" 'BEGIN { printf "%.1f", (b - a) / 1e9 }')
  [ -s "$TMP/nbench-$name" ] && [ -x "$TMP/nbench-$name" ] || { echo "build_native.sh: no executable nbench-$name" >&2; exit 1; }
  if grep -q -i 'fallback image' "$log"; then echo "build_native.sh: the build log of $name reports a fallback image" >&2; exit 1; fi
  bytes=$(stat -c %s "$TMP/nbench-$name"); sha=$(sha256sum "$TMP/nbench-$name" | cut -d' ' -f1)
  {
    echo "image_$name: flags=[-cp <classes>$([ "$cp" = "$TMP/classes" ] || echo ":<staged src/main/resources>") --no-fallback $flags $RES] build_s=$secs bytes=$bytes sha256=$sha"
    echo "image_${name}_log_lines: $(grep -a -i -E 'garbage collector|vectorapi|Fallback|Finished generating|image heap|code area' "$log" | head -8 | tr '\n' '|')"
  } >> "$TMP/BUILD-RECORD.txt"
  echo "IMAGE $name: build $secs s, $bytes bytes, sha256 $sha"
}
build_image vec "--add-modules jdk.incubator.vector -H:+VectorAPISupport" "$TMP/classes:$RESDIR"
build_image scalar "" "$TMP/classes"
build_image engine "--add-modules jdk.incubator.vector" "$TMP/classes:$RESDIR"
# 4. into place: refuse again if the target appeared meanwhile (mv -T never moves into an existing directory)
[ ! -e "$DIR" ] || { echo "build_native.sh: $DIR appeared while building" >&2; exit 1; }
rm -rf -- "$TMP/tiervec/.git" 2>/dev/null || true
mv -T "$TMP" "$DIR"
ok=1
echo "BUILT $DIR"
echo "NATIVE_RUNG=$SHA12-gv$GV$SUFFIX  OWNVEC_SOURCES=tiervec@$FULL"
