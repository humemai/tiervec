#!/usr/bin/env bash
# compile.sh JAVAC OUTDIR: the untimed compile of a kit. The library classes of arm A (src/A) and arm B (src/B), the harness against each, their
# listings, and the checks: the key class differs between A and B, the classes of KIT_SAME_CLASSES do not, the harness compiles to the same bytes
# against both arms (so one set of harness classes runs both), and OUTDIR/ident.json (the key class hash of each arm, which every run is checked
# against). run_ab.sh calls it with the javac of JDK 21. Needs KIT_KEY_CLASS and KIT_SAME_CLASSES (config.env).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
JAVAC="${1:?JAVAC}"
O="${2:?OUTDIR}"
: "${KIT_KEY_CLASS:?}" "${KIT_SAME_CLASSES:?}"
rm -rf "$O/classes-A" "$O/classes-B" "$O/classes-H" "$O/classes-HB"
mkdir -p "$O/classes-A" "$O/classes-B" "$O/classes-H" "$O/classes-HB"
for arm in A B; do
    find "$HERE/src/$arm/main/java" -name '*.java' | LC_ALL=C sort >"$O/sources-$arm.txt"
    "$JAVAC" -d "$O/classes-$arm" --add-modules jdk.incubator.vector @"$O/sources-$arm.txt" >"$O/javac-$arm.log" 2>&1 || { cat "$O/javac-$arm.log" >&2; exit 2; }
done
find "$HERE/harness" -name '*.java' | LC_ALL=C sort >"$O/sources-H.txt"
"$JAVAC" -d "$O/classes-H" --add-modules jdk.incubator.vector -cp "$O/classes-A" @"$O/sources-H.txt" >"$O/javac-H.log" 2>&1 || { cat "$O/javac-H.log" >&2; exit 2; }
"$JAVAC" -d "$O/classes-HB" --add-modules jdk.incubator.vector -cp "$O/classes-B" @"$O/sources-H.txt" >"$O/javac-HB.log" 2>&1 || { cat "$O/javac-HB.log" >&2; exit 2; }
for arm in A B H HB; do
    (cd "$O/classes-$arm" && find . -name '*.class' | LC_ALL=C sort | xargs -d '\n' sha256sum) >"$O/classes-$arm.sha256"
done
cmp -s "$O/classes-H.sha256" "$O/classes-HB.sha256" || { echo "the harness compiles to other bytes against arm B than against arm A" >&2; exit 2; }
changed="$(diff "$O/classes-A.sha256" "$O/classes-B.sha256" | sed -n 's/^[<>] [0-9a-f]*  \.\///p' | LC_ALL=C sort -u || true)"
printf '%s\n' "$changed" >"$O/classes-changed.txt"
printf '%s\n' "$changed" | grep -qxF "$KIT_KEY_CLASS" || { printf 'the key class %s does not differ between A and B; changed:\n%s\n' "$KIT_KEY_CLASS" "$changed" >&2; exit 2; }
for c in $KIT_SAME_CLASSES; do
    [ -f "$O/classes-A/$c" ] || { echo "no class $c in arm A" >&2; exit 2; }
    cmp -s "$O/classes-A/$c" "$O/classes-B/$c" || { echo "the class $c differs between A and B" >&2; exit 2; }
done
both="$(LC_ALL=C comm -12 <(sed 's/^[0-9a-f]*  //' "$O/classes-A.sha256") <(sed 's/^[0-9a-f]*  //' "$O/classes-H.sha256"))"
[ -z "$both" ] || { printf 'the harness directory holds library classes:\n%s\n' "$both" >&2; exit 2; }
sha_a="$(sha256sum "$O/classes-A/$KIT_KEY_CLASS" | cut -d' ' -f1)"
sha_b="$(sha256sum "$O/classes-B/$KIT_KEY_CLASS" | cut -d' ' -f1)"
printf '{"sha": {"A": "%s", "B": "%s"}}\n' "$sha_a" "$sha_b" >"$O/ident.json"
