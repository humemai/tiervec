#!/usr/bin/env bash
# Many writers and readers on one tiervec index (humemai/tiervec#60). One claim per run; the Worker or you start it as `OUT=<claim> bash ./run_ab.sh`:
#   build        compile src/main and src/bench with the JDK of config.env (seconds, untimed)
#   smoke        20,000 rows, 3 s cells, a few cells (a minute or two; checks that the program and the data load)
#   w768-1m      the measurement: 1,000,000 rows at 768 dimensions (Cohere Wikipedia prefix), cells of 60 s, closed-loop grid then paced grid
# Environment: SRC (the checkout holding src/, default ../..), NICE (default 0),
# BUDGET_GB (default 12; the JVM's maximum heap is the same value). Result files go to $OUT/.
# Amended 2026-12-12: no taskset here. The Worker confines the job to the cpus of its claim (HUMEM_HOST_CPUS); this script records Cpus_allowed_list in $OUT/env.txt
# and refuses to run on all CPUs of the host (a timed study needs its own cores). Claim `build` is untimed and is not checked.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
OUT="${OUT:?OUT names the claim}"
SRC="${SRC:-$HERE/../..}"
. ./config.env
JAVA="$GATE_JDK/bin/java"; JAVAC="$GATE_JDK/bin/javac"
CLASSES="${CLASSES:-$HERE/classes}"
mkdir -p "$OUT"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
online="$(cat /sys/devices/system/cpu/online)"
printf 'Cpus_allowed_list=%s online=%s HUMEM_HOST_CPUS=%s nproc=%s nproc_all=%s\n' "$allowed" "$online" "${HUMEM_HOST_CPUS:-}" "$(nproc)" "$(nproc --all)" > "$OUT/env.txt"
case "$OUT" in
  build)
    rm -rf "$CLASSES"; mkdir -p "$CLASSES"
    "$JAVAC" -d "$CLASSES" --add-modules jdk.incubator.vector $(find "$SRC/src/main/java" "$SRC/src/bench/java" -name '*.java') > "$OUT/javac.log" 2>&1
    "$JAVA" -version > "$OUT/java-version.txt" 2>&1
    exit 0 ;;
esac
if [ "$OUT" != smoke ] && [ "$(nproc)" -ge "$(nproc --all)" ]; then
  echo "refused: Cpus_allowed_list=$allowed is every CPU of the host; a timed study needs its own cores (claim with cpus)" | tee "$OUT/REFUSED.txt" >&2
  exit 5
fi
[ -d "$CLASSES" ] || { echo "run the claim build first" >&2; exit 2; }
D="$GATE_DATA/wiki-cohere-768"
BUDGET="${BUDGET_GB:-12}"
XMX_MB="$(awk -v b="$BUDGET" 'BEGIN { printf "%d", b * 1024 }')"
WORK="$GATE_WORK/$OUT"
if [ -e "$WORK" ]; then mv "$WORK" "$WORK.prev-$(date -u +%Y%m%dT%H%M%SZ)"; fi
mkdir -p "$WORK"
case "$OUT" in
  smoke)   ARGS=(--n 20000 --cell-seconds 3 --warmup-seconds 3 --load-writers 2 --writers 0,2 --readers 0,2 --paced-writers 2 --paced-readers 2 --memory-budget-gb 2); XMX_MB=3072 ;;
  w768-1m) ARGS=(--n 1000000 --cell-seconds 60 --memory-budget-gb "$BUDGET") ;;
  *) echo "unknown claim OUT=$OUT" >&2; exit 2 ;;
esac
rc=0
nice -n "${NICE:-0}" "$JAVA" "-Xmx${XMX_MB}m" --add-modules jdk.incubator.vector -cp "$CLASSES" ai.humem.tiervec.ConcurrentWriters \
  --data "$D/wikipedia_base_prefix1M.bin" --queries "$D/wikipedia_query.bin" --metric dot --dir "$WORK" --host-label "${HOST_LABEL:-laptop}" \
  "${ARGS[@]}" > "$OUT/run.log" 2>&1 || rc=$?
cp "$WORK/results.tsv" "$OUT/" 2>/dev/null || true
if [ "$rc" -eq 0 ]; then rm -rf "$WORK"; fi
echo "claim $OUT finished rc=$rc"
exit "$rc"
