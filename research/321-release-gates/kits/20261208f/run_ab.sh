#!/usr/bin/env bash
# Release gates of tiervec (humemai/tiervec#321), one claim per run. The Worker starts it as `bash ./run_ab.sh` with OUT=<claim>:
#   build                         compile src/ with the JDK of config.env (seconds, untimed)
#   check                         the data files are in place with the sizes of the manifest (seconds, untimed)
#   d<dim>-<size>-<budget>-r<N>   run N (1 to 3) of the gates at that dimension and size, alone: ScaleGate gate --only-run N
# 1m: the base file holds more than the 1,000,000 loaded rows on purpose: one run needs 410,000 new vectors for the churn and the writes, of which the 100,000 replaced and deleted rows give back at most 100,000, so at least 310,000 rows must follow the loaded ones; the prefix files of 1M end at row 1,000,000 and ScaleGate refuses them (tiervec#321)
#       dim     d768 or d1536
#       size    1m (1,000,000 rows), 3m (3,000,000: our own derivation, answers computed by the harness), 10m (768 only: the published
#               10,000,000 rows), 7m (1536 only: all 7,414,023 Caselaw vectors)
#       budget  bd the default budget (48 GiB), bs the scaled budget of #321 (1536 only: 4.8 GiB at 1m, 14.4 GiB at 3m, 32 GiB at 7m)
# The result is the harness's own result.txt and gates.tsv, copied to $OUT/. The index of a passed claim is removed, that of a failed one stays.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
OUT="${OUT:?OUT names the claim}"
export PATH="$HOME/.local/bin:$PATH"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: rebuild the folder, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
JAVA="$GATE_JDK/bin/java"; JAVAC="$GATE_JDK/bin/javac"
mkdir -p "$OUT"
case "$OUT" in
  build)
    rm -rf classes; mkdir classes
    "$JAVAC" -d classes --add-modules jdk.incubator.vector $(find src/main/java src/bench/java -name '*.java') > "$OUT/javac.log" 2>&1
    "$JAVA" -version > "$OUT/java-version.txt" 2>&1
    exit 0 ;;
  check)
    uv run --no-project python -I ./check_data.py "$GATE_DATA" "$OUT/check.json"
    exit $? ;;
esac
[[ "$OUT" =~ ^d(768|1536)-(1m|3m|10m|7m)-(bd|bs)-r([1-3])$ ]] || { echo "unknown claim OUT=$OUT" >&2; exit 2; }
DIM="${BASH_REMATCH[1]}"; SIZE="${BASH_REMATCH[2]}"; BUDGET_KIND="${BASH_REMATCH[3]}"; RUN="${BASH_REMATCH[4]}"
[ -d classes ] || { echo "run the claim build first" >&2; exit 2; }
D="$GATE_DATA"
case "$DIM-$SIZE" in
  768-1m)   BASE="$D/wiki-cohere-768/wikipedia_base_prefix10M.bin"; TRUTH=(--truth "$D/wiki-cohere-768/wikipedia-1M");  N=1000000 ;;
  768-3m)   BASE="$D/wiki-cohere-768/wikipedia_base_prefix10M.bin"; TRUTH=();                                          N=3000000 ;;
  768-10m)  BASE="$D/wiki-cohere-768/wikipedia_base_prefix10M.bin"; TRUTH=(--truth "$D/wiki-cohere-768/wikipedia-10M"); N=10000000 ;;
  1536-1m)  BASE="$D/caselaw-1536/caselaw_base_embeddings.bin";     TRUTH=(--truth "$D/caselaw-1536/caselaw_gt_1M.bin"); N=1000000 ;;
  1536-3m)  BASE="$D/caselaw-1536/caselaw_base_embeddings.bin";     TRUTH=();                                          N=3000000 ;;
  1536-7m)  BASE="$D/caselaw-1536/caselaw_base_embeddings.bin";     TRUTH=(--truth "$D/caselaw-1536/caselaw_gt.bin");  N=7414023 ;;
  *) echo "no such size at this dimension: OUT=$OUT" >&2; exit 2 ;;
esac
if [ "$DIM" = 768 ]; then QUERIES="$D/wiki-cohere-768/wikipedia_query.bin"; METRIC=dot; else QUERIES="$D/caselaw-1536/caselaw_query_embeddings.bin"; METRIC=l2; fi
if [ "$BUDGET_KIND" = bd ]; then BUDGET=48; else
  [ "$DIM" = 1536 ] || { echo "the scaled budget is for 1536 only" >&2; exit 2; }
  case "$SIZE" in 1m) BUDGET=4.8 ;; 3m) BUDGET=14.4 ;; 7m) BUDGET=32 ;; *) echo "no scaled budget for $SIZE" >&2; exit 2 ;; esac
fi
# GC log (kit 20261208f): -Xlog:gc* into the claim's result folder $OUT/gc.log, one file (filesize=0: no rotation, so a long run keeps its start)
# the JVM's maximum heap is the budget (#321, choice 2), times GATE_HEAP_SHARE of config.env (default 1: kits up to 20261207d). The anonymous memory of the
# process is the heap that the JVM has filled plus its native memory, so a heap equal to the bar of the anonymous memory cannot pass (kit 20261207d, 10M x 768)
XMX_MB="$(awk -v b="$BUDGET" -v s="${GATE_HEAP_SHARE:-1}" 'BEGIN { printf "%d", b * 1024 * s }')"
WORK="$GATE_WORK/$OUT"
# a claim is not run twice into one directory: the index of an earlier failed claim is kept beside it, never reused
if [ -e "$WORK" ]; then mv "$WORK" "$WORK.prev-$(date -u +%Y%m%dT%H%M%SZ)"; fi
mkdir -p "$WORK"
rc=0
"$JAVA" "-Xmx${XMX_MB}m" "-Xlog:gc*:file=$HERE/$OUT/gc.log:time,uptime,level,tags:filesize=0" --add-modules jdk.incubator.vector -cp classes ai.humem.tiervec.ScaleGate gate \
  --data "$BASE" --queries "$QUERIES" "${TRUTH[@]}" --metric "$METRIC" --n "$N" --memory-budget-gb "$BUDGET" \
  --only-run "$RUN" --dir "$WORK/gate" --host-label mini --repo . || rc=$?
mkdir -p "$OUT/gate"
rsync -a --include='*/' --include='*.txt' --include='*.tsv' --include='*.json' --include='*.log' --exclude='*' "$WORK/gate/" "$OUT/gate/" || true
if [ "$rc" -eq 0 ]; then rm -rf "$WORK"; fi
echo "claim $OUT finished rc=$rc"
exit "$rc"
