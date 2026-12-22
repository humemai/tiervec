#!/usr/bin/env bash
# Runs the two builds of stress.cpp (see the Makefile) for each graph kind, all at once; exit 1 when one fails.
set -euo pipefail
cd "$(dirname "$0")"
out="$(mktemp -d build/stress.XXXXXX)"
export OMP_NUM_THREADS=1 TSAN_OPTIONS=halt_on_error=1:ignore_noninstrumented_modules=1
pids=() n=0
for san in tsan asan; do
  for p in '{"index":"hnswflat","rebuild_dead_frac":0.03}' '{"index":"hnswsq","rerank_k":0,"rebuild_dead_frac":0.03}' '{"index":"hnswsq","rerank_k":50,"rebuild_dead_frac":0.03}'; do
    n=$((n + 1))
    setarch -R "build/stress-$san" "$p" "$out/index-$n" $((n % 2)) 20000 > "$out/log-$n.txt" 2>&1 &
    pids+=($!)
  done
done
rc=0
for i in "${!pids[@]}"; do wait "${pids[$i]}" || { rc=1; echo "run $((i + 1)) failed, see $out/log-$((i + 1)).txt"; }; done
grep -h "^PASS\|^FAIL" "$out"/log-*.txt || rc=1
exit $rc
