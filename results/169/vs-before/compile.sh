#!/usr/bin/env bash
# compile.sh JAVAC OUTDIR: the untimed compile of the vkern169 kit. The library classes of arm A (src/before) and arm B (src/after), the harness once
# against the classes of A, their listings, the check that A and B differ in VKern.class and nothing else, and OUTDIR/ident.json (the two
# VKern.class hashes, which every run is checked against). run_ab.sh calls it with the javac of JDK 21.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
JAVAC="${1:?JAVAC}"
O="${2:?OUTDIR}"
rm -rf "$O/classes-A" "$O/classes-B" "$O/classes-H"
mkdir -p "$O/classes-A" "$O/classes-B" "$O/classes-H"
for pair in "A before" "B after"; do
    read -r arm tree <<<"$pair"
    find "$HERE/src/$tree/main/java" -name '*.java' | LC_ALL=C sort >"$O/sources-$arm.txt"
    "$JAVAC" -d "$O/classes-$arm" --add-modules jdk.incubator.vector @"$O/sources-$arm.txt" >"$O/javac-$arm.log" 2>&1 || { cat "$O/javac-$arm.log" >&2; exit 2; }
done
find "$HERE/harness" -name '*.java' | LC_ALL=C sort >"$O/sources-H.txt"
"$JAVAC" -d "$O/classes-H" --add-modules jdk.incubator.vector -cp "$O/classes-A" @"$O/sources-H.txt" >"$O/javac-H.log" 2>&1 || { cat "$O/javac-H.log" >&2; exit 2; }
for arm in A B H; do
    (cd "$O/classes-$arm" && find . -name '*.class' | LC_ALL=C sort | xargs -d '\n' sha256sum) >"$O/classes-$arm.sha256"
done
changed="$(diff "$O/classes-A.sha256" "$O/classes-B.sha256" | sed -n 's/^[<>] [0-9a-f]*  //p' | LC_ALL=C sort -u || true)"
[ "$changed" = "./ai/humem/tiervec/VKern.class" ] || { printf 'the class directories of A and B differ in:\n%s\n' "$changed" >&2; exit 2; }
both="$(LC_ALL=C comm -12 <(sed 's/^[0-9a-f]*  //' "$O/classes-A.sha256") <(sed 's/^[0-9a-f]*  //' "$O/classes-H.sha256"))"
[ -z "$both" ] || { printf 'the harness directory holds library classes:\n%s\n' "$both" >&2; exit 2; }
sha_a="$(sha256sum "$O/classes-A/ai/humem/tiervec/VKern.class" | cut -d' ' -f1)"
sha_b="$(sha256sum "$O/classes-B/ai/humem/tiervec/VKern.class" | cut -d' ' -f1)"
printf '{"vkern": {"A": "%s", "B": "%s"}}\n' "$sha_a" "$sha_b" >"$O/ident.json"
