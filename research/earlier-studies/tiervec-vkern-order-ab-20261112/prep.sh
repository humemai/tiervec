#!/usr/bin/env bash
# REMOVE WHEN: humemai/tiervec#105 is merged or closed and the numbers are in it (README.md).
# prep.sh: UNTIMED preparation of the study, called by run_ab.sh under the timed lock (the compile runs on the study cores, $CPUS, set by run_ab.sh):
#   1. the source identity: under src/main the two commits differ in VKern.java and nothing else; GraphTest.java and GraphT.java are the same blobs;
#   2. a detached worktree of each commit under $W (disk, not /tmp);
#   3. src/main of each arm compiled by the JDK 21 javac (the way tiervec-measure-20261112/run.sh does it) into $MAIN_A and $MAIN_B;
#   4. the harness compiled ONCE against arm A's classes: GraphTest and GraphT from A's src/test, VKernMicro.java and BenchMain.java from this folder, into $HARN (test-side classes only, no VKern);
#   5. the class identity: the sha256 of the listing of every class file per directory, the sha256 of VKern.class per arm, and the check that the two arms differ in VKern.class only. Written to $W/ident.env.
# Exit 0 = ready, 2 = something does not match (a message says what). Re-running it rebuilds everything.
set -u
H=$(cd "$(dirname "$0")" && pwd); . "$H/env.sh" || exit 1
CPUS=${CPUS:?CPUS (the study cores) must be set}
die() { echo "prep.sh: $*" >&2; exit 2; }
mkdir -p "$W"
for d in "$JDK25" "$JDK21"; do [ -x "$d/bin/java" ] && [ -x "$d/bin/javac" ] || die "no JDK tree at $d"; done
[ "$(git -C "$REPO" diff --name-only "$SHA_A" "$SHA_B" -- src/main)" = "src/main/java/ai/humem/tiervec/VKern.java" ] || die "under src/main the two commits do not differ in VKern.java only"
for f in GraphTest GraphT; do
  [ "$(git -C "$REPO" rev-parse "${SHA_A}:src/test/java/ai/humem/tiervec/$f.java")" = "$(git -C "$REPO" rev-parse "${SHA_B}:src/test/java/ai/humem/tiervec/$f.java")" ] || die "$f.java differs between the two commits"
done
tree() { # tree SHA DIR: a detached worktree of SHA at DIR (made once, never modified)
  local sha=$1 wt=$2
  [ -d "$wt" ] || git -C "$REPO" worktree add --detach "$wt" "$sha" >&2 || return 1
  [ "$(git -C "$wt" rev-parse HEAD)" = "$sha" ] || { echo "worktree $wt is not at $sha" >&2; return 1; }
  [ -z "$(git -C "$wt" status --porcelain --untracked-files=no)" ] || { echo "worktree $wt has modified files" >&2; return 1; }
}
tree "$SHA_A" "$WA" || die "worktree of $SHA_A"
tree "$SHA_B" "$WB" || die "worktree of $SHA_B"
JC=$JDK21/bin/javac
build_main() { # build_main WORKTREE OUTDIR
  local wt=$1 out=$2
  rm -rf "$out"; mkdir -p "$out"
  find "$wt/src/main/java" -name '*.java' | LC_ALL=C sort > "$out.sources"
  taskset -c "$CPUS" "$JC" -nowarn -d "$out" --add-modules jdk.incubator.vector @"$out.sources" || die "javac of src/main in $wt failed"
}
build_main "$WA" "$MAIN_A"
build_main "$WB" "$MAIN_B"
rm -rf "$HARN"; mkdir -p "$HARN"
taskset -c "$CPUS" "$JC" -nowarn -d "$HARN" --add-modules jdk.incubator.vector -cp "$MAIN_A" -sourcepath "$WA/src/test/java" \
  "$WA/src/test/java/ai/humem/tiervec/GraphTest.java" "$H/VKernMicro.java" "$H/BenchMain.java" || die "javac of the harness failed"
for c in GraphTest GraphT VKernMicro BenchMain; do [ -f "$HARN/ai/humem/tiervec/$c.class" ] || die "the harness directory has no $c.class"; done
[ -z "$(find "$HARN" \( -name 'VKern.class' -o -name 'VKern$*.class' -o -name 'VKernels*.class' \))" ] || die "the harness directory holds a VKern class: the arms would not differ by class directory alone"
listing "$MAIN_A" > "$W/classes-A.sha256"; listing "$MAIN_B" > "$W/classes-B.sha256"; listing "$HARN" > "$W/classes-harness.sha256"
[ -s "$W/classes-A.sha256" ] && [ -s "$W/classes-B.sha256" ] || die "an empty class listing"
dl=$(diff "$W/classes-A.sha256" "$W/classes-B.sha256" | grep '^[<>]')
[ -n "$dl" ] || die "the two arms compiled to identical class files: arm B would not be a different arm"
[ -z "$(printf '%s\n' "$dl" | grep -vE '/VKern(\$[^/]*)?\.class$')" ] || die "the arms differ in more than VKern.class: $(printf '%s\n' "$dl" | grep -vE '/VKern(\$[^/]*)?\.class$' | head -3)"
VA=$(sha256sum "$MAIN_A/ai/humem/tiervec/VKern.class" | cut -d' ' -f1); VB=$(sha256sum "$MAIN_B/ai/humem/tiervec/VKern.class" | cut -d' ' -f1)
[ "$VA" != "$VB" ] || die "VKern.class is the same in both arms"
{ echo "VKERN_SHA_A=$VA"; echo "VKERN_SHA_B=$VB"
  echo "TREE_SHA_A=$(sha256sum "$W/classes-A.sha256" | cut -d' ' -f1)"; echo "TREE_SHA_B=$(sha256sum "$W/classes-B.sha256" | cut -d' ' -f1)"
  echo "HARN_SHA=$(sha256sum "$W/classes-harness.sha256" | cut -d' ' -f1)"; } > "$W/ident.env.new"
mv "$W/ident.env.new" "$W/ident.env"
verify_ident || die "the class directories do not hash to what was just recorded"
echo "prep.sh ok: A=$SHA_A B=$SHA_B; VKern.class A $VA B $VB; the arms differ in: $(printf '%s\n' "$dl" | awk '{print $3}' | sort -u | tr '\n' ' ')"
