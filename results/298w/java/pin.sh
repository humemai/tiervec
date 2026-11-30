#!/usr/bin/env bash
# night3-tv298w-java: pin the kit to one tiervec commit. Exports src/main/java and src/bench/java of COMMIT (git archive, no worktree), compiles
# them with the pinned JDK as the CI benchmark job does, packs one jar with fixed entry dates, and writes config.env, jdk.sha256 and
# SHA256SUMS. It is a build: run it as `flock ~/build-scratch/heavy-N.lock flock -s -w 60 ~/build-scratch/laptop-timed.lock nice -n 19
# taskset -c 12-15 bash pin.sh COMMIT`, never while a timed study runs.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
[ $# = 1 ] || { echo "usage: pin.sh COMMIT" >&2; exit 2; }
REPO=$HOME/repos/humemai/tiervec
B=$HOME/build-scratch/night3
JDK=$HOME/build-scratch/tv12b/jdk25
RUNTIME=25.0.5+8-LTS
full="$(git -C "$REPO" rev-parse --verify "$1^{commit}")"
short=${full:0:10}
jv="$("$JDK/bin/java" -version 2>&1)"
case "$jv" in *"$RUNTIME"*) ;; *) echo "$JDK is not $RUNTIME" >&2; exit 2 ;; esac
src=$B/src-$short classes=$B/classes-$short jar=$B/scanbelow-$short.jar
rm -rf "$src" "$classes"
mkdir -p "$src" "$classes"
git -C "$REPO" archive "$full" src/main/java src/bench/java | tar -x -C "$src"
(cd "$src" && find src/main/java src/bench/java -name '*.java' | LC_ALL=C sort >"$B/sources-$short.txt")
(cd "$src" && "$JDK/bin/javac" -J-Xmx1g -d "$classes" --add-modules jdk.incubator.vector "@$B/sources-$short.txt")
[ -f "$classes/ai/humem/tiervec/ScanBelow.class" ] || { echo "no ScanBelow in $full" >&2; exit 2; }
grep -a -q walk-first "$classes/ai/humem/tiervec/ScanBelow.class" || { echo "ScanBelow of $full has no --walk-first" >&2; exit 2; }
rm -f "$jar.new"
"$JDK/bin/jar" --create --file "$jar.new" --date=2026-12-01T00:00:00Z -C "$classes" .
mv "$jar.new" "$jar"
(cd "$JDK" && sha256sum release bin/java lib/server/libjvm.so lib/modules) >"$HERE/jdk.sha256.new"
mv "$HERE/jdk.sha256.new" "$HERE/jdk.sha256"
cat >"$HERE/config.env.new" <<EOF
# night3-tv298w-java: the pinned inputs of the Java walk-first check (humemai/tiervec#298, PR #306). Written by pin.sh, sourced by run_ab.sh.
N1_TIERVEC_COMMIT=$full
N1_JAR=\$HOME/build-scratch/night3/scanbelow-$short.jar
N1_JAR_SHA256=$(sha256sum <"$jar" | cut -d' ' -f1)
N1_JDK=\$HOME/build-scratch/tv12b/jdk25
N1_JAVA_RUNTIME=$RUNTIME
N1_JVM_FLAGS="-Xms3g -Xmx3g -XX:+AlwaysPreTouch -XX:+ExitOnOutOfMemoryError --add-modules jdk.incubator.vector"
N1_GRAPHS=\$HOME/build-scratch/tv12b/graphs
N1_SIFT=\$HOME/build-scratch/kits28-data/sift128-l2
N1_DBPEDIA=\$HOME/build-scratch/tv12b/data/dbpedia
N1_ROUNDS=10
N1_PASSES=2
N1_QUERIES=100
N1_SHARES=0.001,0.01,0.02,0.05,0.5
EOF
mv "$HERE/config.env.new" "$HERE/config.env"
rm -rf "$src" "$classes" "$B/sources-$short.txt"
(cd "$HERE" && sha256sum config.env run_ab.sh pin.sh analyze.py lanes_idle.py graphs.sha256 data.sha256 jdk.sha256 >SHA256SUMS.new && mv SHA256SUMS.new SHA256SUMS)
echo "pinned $full: $jar"
cat "$HERE/config.env"
