#!/usr/bin/env bash
# The memory that the live graph and the tier hold per row (issues #181 and #164; docs/BENCHMARKS.md, "Memory per row"). Counts and bytes only.
#
#   .github/scripts/memory-per-row.sh bytes
#       the live graph and the tier at 20, 200, and 2,000 rows at 768 dimensions, with the library as it is (CHUNK_SHIFT of GraphIndex.java) and
#       with CHUNK_SHIFT 6 in a copy of it, in fresh JVMs; checks the bars of results/memory-per-row/bars.properties, and that the check fails
#       when a bar is not met. About 2 minutes.
#   .github/scripts/memory-per-row.sh layout DIM ROWS
#       one rebuild of ROWS rows with the library's defaults, a checkpoint, and four openings of it in fresh JVMs: AUTO with a budget that the
#       rows fit in, AUTO with a budget that they do not fit in, HEAP, and MAPPED. Prints the heap that stays used after a full GC, and
#       checks which layout the library took. The two budgets are computed from Layout.tierBytes, the arithmetic of the library's own choice.
#
# Output goes to target/memory-per-row (or $OUT). The JDK is the one on the PATH.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=${OUT:-target/memory-per-row}
bars=results/memory-per-row/bars.properties
mkdir -p "$out"
vm=(--add-modules jdk.incubator.vector)

compile() { # SRC_MAIN CLASSES
  mkdir -p "$2"
  { find "$1" -name '*.java'; find java/src/bench/java -name '*.java'; } > "$2.sources"
  javac -nowarn -d "$2" "${vm[@]}" @"$2.sources" 2>&1 | grep -v -E 'incubating|ExtendedOpenOption|^ *\^|^1 warning|^2 warnings|FileChannel.open' || true
}
prog=ai.humem.tiervec.MemoryPerRow

case "${1:-}" in
  bytes)
    rm -rf "$out/shipped" "$out/changed" "$out/changed-src"
    compile java/src/main/java "$out/shipped"
    # the same library with one number changed: the anchor is asserted to exist once
    mkdir -p "$out/changed-src"
    cp -r java/src/main/java/. "$out/changed-src/"
    f="$out/changed-src/ai/humem/tiervec/GraphIndex.java"
    test "$(grep -c 'static final int CHUNK_SHIFT = 10, CHUNK = 1 << CHUNK_SHIFT, MASK = CHUNK - 1;' "$f")" -eq 1
    sed -i 's/static final int CHUNK_SHIFT = 10, CHUNK/static final int CHUNK_SHIFT = 6, CHUNK/' "$f"
    test "$(grep -c 'static final int CHUNK_SHIFT = 6, CHUNK' "$f")" -eq 1
    compile "$out/changed-src" "$out/changed"
    java -Xmx512m "${vm[@]}" -cp "$out/shipped" $prog self-check
    for arm in shipped changed; do
      : > "$out/$arm.txt"
      for kind in graph tier; do
        for n in 20 200 2000; do
          # a fixed region size: a chunk of 1,024 slots is a humongous object of G1, and what it wastes depends on the size of a region
          java -Xmx1g -XX:G1HeapRegionSize=1m "${vm[@]}" -cp "$out/$arm" $prog "$kind" 768 "$n" 2>&1 | grep '^MEMROW ' >> "$out/$arm.txt"
        done
      done
      cat "$out/$arm.txt"
    done
    test "$(wc -l < "$out/shipped.txt")" -eq 6
    test "$(wc -l < "$out/changed.txt")" -eq 6
    java "${vm[@]}" -cp "$out/shipped" $prog check "$bars" "$out/shipped.txt" "$out/changed.txt" | tee "$out/check.txt"
    # the control: a bar that is not met, and a bar file that names another chunk, each make the check exit with 1
    sed 's/^changed.graph.maxOverShipped.20=.*/changed.graph.maxOverShipped.20=0.01/' "$bars" > "$out/control-bar.properties"
    sed 's/^shipped.chunk=.*/shipped.chunk=2048/' "$bars" > "$out/control-chunk.properties"
    for c in control-bar control-chunk; do
      code=0
      java "${vm[@]}" -cp "$out/shipped" $prog check "$out/$c.properties" "$out/shipped.txt" "$out/changed.txt" > "$out/$c.txt" || code=$?
      echo "control $c: exit code $code"
      test "$code" -eq 1
      grep -q 'status=FAIL$' "$out/$c.txt"
    done
    ;;
  layout)
    dim=${2:?DIM} rows=${3:?ROWS}
    rm -rf "$out/dir-$dim"
    compile java/src/main/java "$out/shipped"
    : > "$out/layout-$dim.txt"
    java -Xmx8g "${vm[@]}" -cp "$out/shipped" $prog build "$dim" "$rows" "$out/dir-$dim" | tee -a "$out/layout-$dim.txt"
    for mode in auto-room auto-tight heap mapped; do
      java -Xmx8g "${vm[@]}" -cp "$out/shipped" $prog layout "$dim" "$rows" "$mode" "$out/dir-$dim" | tee -a "$out/layout-$dim.txt"
    done
    java "${vm[@]}" -cp "$out/shipped" $prog check-layout "$bars" "$out/layout-$dim.txt" | tee "$out/layout-check-$dim.txt"
    ;;
  *)
    echo "use: memory-per-row.sh bytes | memory-per-row.sh layout DIM ROWS" >&2
    exit 2
    ;;
esac
