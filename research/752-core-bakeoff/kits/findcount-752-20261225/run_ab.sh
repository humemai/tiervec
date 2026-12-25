#!/usr/bin/env bash
# Which live rows a search for their own vector does not find, after a stream of changes, per library (humemai/tiervec#752). Untimed: counts only.
# OUT=<lib>.<form>-<size>[-smoke|-fresh|-cost|-hard|-updates]   -fresh: only builds of rows drawn at random, no changes
#   -cost: such a build, 2,000 adds, 2,000 updates: the instructions of each and of a search at many beams
#   -updates: the changes of -cost without the costs, then a fresh build of the same final rows
#   -hard: 4 times 80% of the rows new or updated between two searches, 10 seeds
#   lib: a file libs/<lib>.so (libs/SOURCES names its commit); a new version of tiervec needs only its file there
#   form: flat, layers (tiervec); inplace: flat with graph.inPlace; store, disk (DiskANN3: our store, Microsoft's diskann-inmem), with r64 a degree of 64, l<n> a build beam of n, full: fp32 rows, nb: tiervec without the 1-bit copy, one: one thread; qdrant
#   size: 1000, 5000, 20000
# results/$OUT/{rows.jsonl,console.txt,VERDICT}. Exit: 0 passed, 1 failed, 2 usage.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; OUT="${OUT:?OUT names the task}"
[[ "$OUT" =~ ^([a-z0-9]+)\.(flat|inplace|layers|store|disk|qdrant)(r64)?(l[0-9]+)?(full|nb)?(one)?-(1000|5000|20000)(-smoke|-fresh|-cost|-hard|-updates)?$ ]] || { echo "bad label $OUT" >&2; exit 2; }
so="$HERE/libs/${BASH_REMATCH[1]}.so"; form="${BASH_REMATCH[2]}"; r="${BASH_REMATCH[3]#r}"; l="${BASH_REMATCH[4]#l}"; full="${BASH_REMATCH[5]}"; one="${BASH_REMATCH[6]}"; n="${BASH_REMATCH[7]}"; kind="${BASH_REMATCH[8]}"
R="$HERE/results/$OUT"; mkdir -p "$R"; rm -f "$R/VERDICT"; exec > "$R/console.txt" 2>&1
trap 'rc=$?; if [ $rc = 0 ]; then echo PASS; else echo "FAIL $rc"; fi > "$R/VERDICT"' EXIT
export PATH="$HOME/.local/bin:$PATH" OMP_NUM_THREADS=2 OPENBLAS_NUM_THREADS=2
D="${DATA:-$HOME/build-scratch/mmdb-data/vectors/wiki-cohere-768}"; export POOL="$D/wikipedia_base_prefix1M.bin" QUERIES="$D/wikipedia_query.bin" FULL=1
T=2; B='"graph.sq8":true,"graph.sq8Only":true,"mergeMode":"GROW","tailLimit":500,"deadFraction":0.1'
case "$form" in
    # tiervec scans when the beam is as long as the live rows: half of them keeps it a walk
    flat) FULL=0.5; [ "$full" != nb ] || B="$B,\"oneBitWalk\":\"false\""; P="{$B,\"graph.efConstruction\":${l:-64},\"graph.M\":16,\"graph.flat\":true,\"graph.prunedDegree\":28,\"graph.alpha\":1.1}" ;;
    inplace) FULL=0.5; P="{$B,\"graph.efConstruction\":${l:-64},\"graph.M\":16,\"graph.flat\":true,\"graph.prunedDegree\":28,\"graph.alpha\":1.1,\"graph.inPlace\":true}" ;;
    layers) FULL=0.5; P="{$B,\"graph.efConstruction\":140}" ;;
    store | disk)
        C='"repr":"scalar","bits":8,"rerank":"none","scalar_std":3.0'; [ "$full" != full ] || C='"repr":"full"'
        g='"R":28,"max_degree":32'; [ -z "$r" ] || g='"R":64' # 64: the default of the library
        P="{$C,$g,\"L_build\":${l:-40},\"alpha\":1.2}" ;;
    qdrant) T=1; P='{"m":16,"quantization":"tq8only","rescore":false,"indexing_threshold_kb":2500}' ;;
esac
[ -z "$one" ] || T=1
seeds=1,2,3,4,5; [ "$n" != 5000 ] || seeds=1,2,3,4,5,6,7,8,9,10
rounds=6; per=6
case "$kind" in -smoke) seeds=1; rounds=2; per=5 ;; -fresh) rounds=0; per=1 ;; -cost) rounds=-1; per=9; seeds=1,2,3,4,5 ;; -updates) rounds=-3; per=3; seeds=1,2,3,4,5 ;; -hard) rounds=-2; per=6; seeds=1,2,3,4,5,6,7,8,9,10 ;; esac
echo "$(date -Is) $OUT $(sha256sum "$so") host $(hostname) params $P threads $T"; cat "$HERE/libs/SOURCES"
cd "$HERE"; uv run --no-project --with numpy==2.5.5 python same.py "$OUT" "$so" "$P" "$T" "$n" "$seeds" "$rounds" "$R/lock" | tee "$R/rows.jsonl"
want=$(( $(tr ',' '\n' <<< "$seeds" | wc -l) * per )); got=$(wc -l < "$R/rows.jsonl")
[ "$got" = "$want" ] || { echo "rows $got, want $want"; exit 1; }
