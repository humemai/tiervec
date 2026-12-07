#!/usr/bin/env bash
# build-pinned.sh [SHA|REF]: compile the harness against the tiervec REPOSITORY sources at a pinned commit, into a NEW directory that is never touched again (2026-11-08, the user: new studies use the
# repo at a pinned SHA, not the harness's own stale copies in src/flat, src/graph, src/ivf, src/tier).
#   SHA|REF   a commit of the tiervec clone ($TIERVEC_REPO, default ~/repos/humemai/tiervec); default origin/main AS THE CLONE HAS IT NOW (no fetch: the clone is only read, run `git fetch` there first
#             when a newer main is wanted, e.g. after PR #57 merges). The full SHA and its first 12 characters (SHA12) are resolved here and recorded.
# Output: $PINNED_BASE/harness-pinned-<SHA12><PINNED_SUFFIX>/ with classes/ (what run-pinned.sh, suite.sh and run.sh put on the class path), PINNED-SOURCES.txt (SHA, dates, compiler version, sha256 of every
#   compiled source) and the two staged source trees. PINNED_BASE defaults to ~/build-scratch/own-vector-20261107, PINNED_SUFFIX to empty (the test uses -test-<time>).
# Refuses to run when the target directory exists (one directory per SHA, immutable); builds in a hidden temp directory and renames it into place only after the compile and the record succeeded.
# Sources compiled: src/harness/*.java (NOT src/common, src/flat, src/graph, src/ivf, src/tier: the repo has all their classes) with ONE source change in the STAGED copy of Bench.java (pinned-shims/patch_bench.py:
#   a "sources" column from OWNVEC_SOURCES), plus the repo's src/main/java/**/*.java exported with `git archive` (a read of committed objects: the clone's work tree and HEAD are never touched).
#   Optional shims for API differences go in src/pinned-shims/harness/*.java (replace the staged harness file of the same name) and src/pinned-shims/vec/*.java (replace or add a file in com/humemai/vec); none is needed at 5cd9fe2.
# env: JDK, TIERVEC_REPO, PINNED_BASE, PINNED_SUFFIX, PINNED_DRYRUN=1 (do everything except the compiler; used to check the staging).
# Never touches the default classes directory ($B/harness/classes, written by build.sh): a different directory per SHA, and nothing here reads or writes the default one.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd)
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
JAVAC=$JDK/bin/javac
REPO=${TIERVEC_REPO:-~/repos/humemai/tiervec}
B=${PINNED_BASE:-~/build-scratch/own-vector-20261107}
SUFFIX=${PINNED_SUFFIX:-}
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP=$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
[ $# -le 1 ] || { echo "usage: build-pinned.sh [SHA|REF]" >&2; exit 2; }
ARG=${1:-origin/main}
case "$SUFFIX" in ''|-[A-Za-z0-9._-]*) ;; *) echo "build-pinned.sh: PINNED_SUFFIX must be empty or start with - and use letters, digits . _ -" >&2; exit 2;; esac
FULL=$(git -C "$REPO" rev-parse --verify --quiet "${ARG}^{commit}") || { echo "build-pinned.sh: '$ARG' is not a commit of $REPO" >&2; exit 2; }
SHA12=${FULL:0:12}
NAME=harness-pinned-$SHA12$SUFFIX
DIR=$B/$NAME
if [ -e "$DIR" ]; then echo "build-pinned.sh: $DIR exists; one directory per SHA, immutable. Use it (PINNED=$SHA12$SUFFIX) or choose another PINNED_SUFFIX." >&2; exit 2; fi
mkdir -p "$B"
TMP=$B/.$NAME.tmp-$$
[ ! -e "$TMP" ] || { echo "build-pinned.sh: $TMP exists" >&2; exit 2; }
ok=0
cleanup() { if [ "$ok" != 1 ] && [ -d "$TMP" ]; then case "$TMP" in "$B"/.harness-pinned-*.tmp-*) rm -rf -- "$TMP";; esac; fi; }
trap cleanup EXIT
mkdir -p "$TMP/tiervec" "$TMP/harness" "$TMP/classes"
echo "build-pinned.sh: start $(date -Is) ref=$ARG sha=$FULL target=$DIR"
# 1. the repo sources at the SHA, from the object database (read only)
git -C "$REPO" archive --format=tar "$FULL" src/main/java | tar -x -C "$TMP/tiervec"
LIB=$TMP/tiervec/src/main/java/com/humemai/vec
{ [ -s "$LIB/TieredIndex.java" ] && [ -s "$LIB/VecIndex.java" ]; } || { echo "build-pinned.sh: $FULL has no src/main/java/com/humemai/vec/TieredIndex.java and VecIndex.java" >&2; exit 1; }
# 2. the harness: a staged copy, the one patch, the optional shims
cp "$SRC"/harness/*.java "$TMP/harness/"
uv run --no-project python -I "$SRC/pinned-shims/patch_bench.py" "$TMP/harness"
shopt -s nullglob
for f in "$SRC"/pinned-shims/harness/*.java; do cp "$f" "$TMP/harness/$(basename "$f")"; echo "build-pinned.sh: shim harness/$(basename "$f")"; done
for f in "$SRC"/pinned-shims/vec/*.java; do cp "$f" "$LIB/$(basename "$f")"; echo "build-pinned.sh: shim vec/$(basename "$f")"; done
shopt -u nullglob
# 3. the source list and its record
( cd "$TMP" && { find harness -maxdepth 1 -name '*.java'; find tiervec/src/main/java -name '*.java'; } | LC_ALL=C sort > sources.list )
NSRC=$(wc -l < "$TMP/sources.list")
[ "$NSRC" -gt 30 ] || { echo "build-pinned.sh: only $NSRC sources listed" >&2; exit 1; }
if [ "${PINNED_DRYRUN:-0}" = 1 ]; then JV="DRYRUN (compiler not run)"; else JV=$("$JAVAC" -version 2>&1 | head -1); fi
{
  echo "tiervec_sha: $FULL"
  echo "tiervec_sha12: $SHA12"
  echo "tiervec_ref: $ARG"
  echo "tiervec_repo: $REPO"
  echo "tiervec_commit: $(git -C "$REPO" log -1 --format='%cI %s' "$FULL")"
  echo "built: $(date -Is)"
  echo "javac: $JV"
  echo "jdk: $JDK"
  echo "harness_dir: $SRC/harness (staged copy; Bench.java patched by pinned-shims/patch_bench.py, shims: pinned-shims/harness and pinned-shims/vec)"
  echo "harness_original_Bench_sha256: $(sha256sum "$SRC/harness/Bench.java" | cut -d' ' -f1)"
  echo "sources: $NSRC"
  echo "sources_sha256: $(cd "$TMP" && xargs sha256sum < sources.list | sha256sum | cut -d' ' -f1)"
  echo "classes: $DIR/classes"
  echo "--- sha256 of every compiled source (path relative to the build directory: harness/ = staged harness, tiervec/ = git archive of the SHA)"
  ( cd "$TMP" && xargs sha256sum < sources.list )
} > "$TMP/PINNED-SOURCES.txt"
# 4. compile (the same flags as build.sh: JDK 25, Vector API module, 3 GB memory cap, timeout)
if [ "${PINNED_DRYRUN:-0}" = 1 ]; then
  echo "build-pinned.sh: DRYRUN, compiler not run ($NSRC sources)"
else
  ( cd "$TMP" && systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 900 "$JAVAC" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$TMP/classes" @sources.list )
  { [ -s "$TMP/classes/com/humemai/vec/TieredIndex.class" ] && [ -s "$TMP/classes/com/humemai/vec/harness/Bench.class" ]; } || { echo "build-pinned.sh: classes missing after the compile" >&2; exit 1; }
fi
# 5. into place: refuse again if the target appeared meanwhile (mv -T never moves into an existing directory)
[ ! -e "$DIR" ] || { echo "build-pinned.sh: $DIR appeared while building" >&2; exit 1; }
mv -T "$TMP" "$DIR"
ok=1
echo "COMPILE ok -> $DIR/classes"
echo "PINNED=$SHA12$SUFFIX  OWNVEC_SOURCES=tiervec@$FULL"
