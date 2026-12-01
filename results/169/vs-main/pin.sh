#!/usr/bin/env bash
# night4-tv169-lanesum: pin the kit. COMMIT_A is tiervec main (arm A, and the harness of results/169/harness); VKERN_COMMIT holds the
# VKern.java of arm B (the head of PR #214). Exports with git archive and git show (no worktree, no checkout), builds under
# ~/build-scratch/night4/ with the javac of JDK 21 as the first two #169 studies did (both JDKs run the same class files), checks that
# A and B differ in VKern.class and nothing else, and writes ident.json, classes.sha256, sources.sha256, jdk.sha256, config.env and
# SHA256SUMS into the kit. It is a build: run it as `flock ~/build-scratch/heavy-N.lock flock -s -w 600 ~/build-scratch/laptop-timed.lock
# nice -n 10 taskset -c 12-15 bash pin.sh COMMIT_A VKERN_COMMIT`, never while a timed study runs.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
[ $# = 2 ] || { echo "usage: pin.sh COMMIT_A VKERN_COMMIT" >&2; exit 2; }
REPO=$HOME/repos/humemai/tiervec
B=$HOME/build-scratch/night4
JDK21=$HOME/build-scratch/exact-scan-micro-20261106/jdk21
JDK25=$HOME/build-scratch/tv12b/jdk25
RT21=21.0.12+8-LTS
RT25=25.0.5+8-LTS
VK=src/main/java/ai/humem/tiervec/VKern.java
a="$(git -C "$REPO" rev-parse --verify "$1^{commit}")"
v="$(git -C "$REPO" rev-parse --verify "$2^{commit}")"
grep -qF "JAVA_RUNTIME_VERSION=\"$RT21\"" "$JDK21/release" || { echo "$JDK21 is not $RT21" >&2; exit 2; }
grep -qF "JAVA_RUNTIME_VERSION=\"$RT25\"" "$JDK25/release" || { echo "$JDK25 is not $RT25" >&2; exit 2; }
build=$B/build-${a:0:10}-${v:0:10}
src=$B/src-${a:0:10}-${v:0:10}
rm -rf "$build" "$src"
mkdir -p "$build/classes-A" "$build/classes-B" "$build/classes-H" "$src/A" "$src/B"
git -C "$REPO" archive "$a" src/main/java results/169/harness | tar -x -C "$src/A"
cp -a "$src/A/src" "$src/B/"
git -C "$REPO" show "$v:$VK" >"$src/B/$VK"
cmp -s "$src/A/$VK" "$src/B/$VK" && { echo "VKern.java of $v equals that of $a: nothing to compare" >&2; exit 2; }
d="$(diff -rq "$src/A/src" "$src/B/src" || true)"
[ "$d" = "Files $src/A/$VK and $src/B/$VK differ" ] || { printf 'the two source trees differ in more than VKern.java:\n%s\n' "$d" >&2; exit 2; }
for arm in A B; do
    (cd "$src/$arm" && find src/main/java -name '*.java' | LC_ALL=C sort >"$build/sources-$arm.txt")
    (cd "$src/$arm" && "$JDK21/bin/javac" -J-Xmx1g -d "$build/classes-$arm" --add-modules jdk.incubator.vector "@$build/sources-$arm.txt") \
        >"$build/javac-$arm.log" 2>&1 || { cat "$build/javac-$arm.log" >&2; exit 2; }
done
(cd "$src/A" && find results/169/harness -name '*.java' | LC_ALL=C sort >"$build/sources-H.txt")
(cd "$src/A" && "$JDK21/bin/javac" -J-Xmx1g -d "$build/classes-H" --add-modules jdk.incubator.vector -cp "$build/classes-A" "@$build/sources-H.txt") \
    >"$build/javac-H.log" 2>&1 || { cat "$build/javac-H.log" >&2; exit 2; }
for arm in A B H; do
    (cd "$build/classes-$arm" && find . -type f | LC_ALL=C sort | xargs -d '\n' sha256sum) >"$build/classes-$arm.sha256"
done
changed="$(diff "$build/classes-A.sha256" "$build/classes-B.sha256" | sed -n 's/^[<>] [0-9a-f]*  //p' | LC_ALL=C sort -u || true)"
[ "$changed" = "./ai/humem/tiervec/VKern.class" ] || { printf 'the class trees of A and B differ in:\n%s\n' "$changed" >&2; exit 2; }
both="$(LC_ALL=C comm -12 <(sed 's/^[0-9a-f]*  //' "$build/classes-A.sha256") <(sed 's/^[0-9a-f]*  //' "$build/classes-H.sha256"))"
[ -z "$both" ] || { printf 'the harness tree holds library classes:\n%s\n' "$both" >&2; exit 2; }
sha_a="$(sha256sum "$build/classes-A/ai/humem/tiervec/VKern.class" | cut -d' ' -f1)"
sha_b="$(sha256sum "$build/classes-B/ai/humem/tiervec/VKern.class" | cut -d' ' -f1)"
printf '{"vkern": {"A": "%s", "B": "%s"}}\n' "$sha_a" "$sha_b" >"$HERE/ident.json.new"
mv "$HERE/ident.json.new" "$HERE/ident.json"
(cd "$build" && find classes-A classes-B classes-H -type f | LC_ALL=C sort | xargs -d '\n' sha256sum) >"$HERE/classes.sha256.new"
mv "$HERE/classes.sha256.new" "$HERE/classes.sha256"
(cd "$src" && find A B -type f | LC_ALL=C sort | xargs -d '\n' sha256sum) >"$HERE/sources.sha256.new"
mv "$HERE/sources.sha256.new" "$HERE/sources.sha256"
for jdk in "$JDK21" "$JDK25"; do
    (cd "$jdk" && sha256sum release bin/java lib/server/libjvm.so lib/modules) | sed "s#  #  ${jdk/#$HOME/\$HOME}/#"
done >"$HERE/jdk.sha256.new"
mv "$HERE/jdk.sha256.new" "$HERE/jdk.sha256"
cat >"$HERE/config.env.new" <<EOF
# night4-tv169-lanesum: the pins of the third #169 study (humemai/tiervec#169, rules in results/169/README.md). Written by pin.sh,
# sourced by run_ab.sh (every line exported). A pin that changes is a new study.
VK_COMMIT_A=$a
VK_COMMIT_B_VKERN=$v
VK_BUILD=\$HOME/build-scratch/night4/build-${a:0:10}-${v:0:10}
VK_JDK21=\$HOME/build-scratch/exact-scan-micro-20261106/jdk21
VK_JDK21_RUNTIME=$RT21
VK_JDK25=\$HOME/build-scratch/tv12b/jdk25
VK_JDK25_RUNTIME=$RT25
# a unit starts when the package is at most this warm (C), after at most VK_GATE_MAX_S seconds of waiting; the wait is recorded
VK_GATE_C=80
VK_GATE_MAX_S=180
# no new unit after this many hours of one launch (nor within 10 minutes of the Worker's NIGHT_DEADLINE)
VK_DEADLINE_H=6
EOF
mv "$HERE/config.env.new" "$HERE/config.env"
rm -rf "$src"
(cd "$HERE" && sha256sum config.env run_ab.sh pin.sh study.py analyze.py lanes_idle.py ident.json classes.sha256 sources.sha256 jdk.sha256 >SHA256SUMS.new &&
    mv SHA256SUMS.new SHA256SUMS)
echo "pinned A=$a, VKern.java of B from $v: $build"
cat "$HERE/ident.json" "$HERE/config.env"
