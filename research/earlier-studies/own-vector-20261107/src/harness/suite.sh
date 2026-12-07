#!/usr/bin/env bash
# suite.sh <gt|dataset> <group>: the 100k measurement groups, one per queue line (see queue-lines.txt). Untimed, descriptive rows into results/ (OWNVEC_RESULTS).
#   suite.sh gt <dataset>                      exact ground truth, top 100 (writes the cache; run first)
#   suite.sh <dataset> jvector                 jvector fp32 recall sweep, mixed (the BQ rerank sweep moved to jvector-bq, fairness fix 2026-11-07)
#   suite.sh <dataset> flat                    flat exact, SQ8 and BINARY recall sweeps over rerankFactor, mixed (SQ8)
#   suite.sh <dataset> graph                   graph tier fp32 and sq8 recall sweeps over efSearch, mixed
#   suite.sh <dataset> yardstick               hnswlib, FAISS HNSW, flat, IVF flat, IVF PQ, IVF SQ8 and LanceDB (C++ or Rust via Python), single thread where the API allows
#   suite.sh <dataset> ivf                     the in-house IVF index: nprobe sweep 1:2:4:8:16:32:64:128, mixed (class com.humemai.vec.IvfIndex, src/ivf; rows tagged own-vector-20261107-fix4, README "IVF rules")
#   suite.sh <dataset> tier                    the in-house tiered index: ef sweep (rebuild per value), mixed with tailLimit 2000 (default), 500 and 10000
#   suite.sh <dataset> jvector-bq              jvector BQ rerank sweep, rerankMode=k (rerankK = k * rerankFactor), rerankFactor 1:5:10:20:50:100, all three datasets including sift128 (rows tagged own-vector-20261107-fix1)
#   suite.sh <dataset> tier-diag               why the tier is 2 to 3.5x slower than the graph tier (README, "Tier diagnosis rules T6 to T8"): graph, natural tier, tier after mergeNow, S = 1 2 4 8 16 50 segments, S=1 plus a 2000 tail; ef 20:50:100:200 on one build per arm (rows tagged fix3)
#   suite.sh <dataset> tier-policy             the merge-policy and tail experiment (README, "Tier policy rules T9 to T12"): graph, default tier, maxSegments 1 2 3 4 8 (mergeFan 2), S=2 forced with tails 250 500 1000 2000 in fp32 and sq8, splitBeam at S=4 and 8, mixed phases for caps 2 4 8; rows tagged fix5
#   suite.sh <dataset> tier-p99                why the tier's query p99 is 2 to 7x its quiet p99 in the heavy insert phase (README, "Tier p99 under heavy inserts: rules T13 to T16"): 13 arms x 5 fresh JVMs of the 300 x 20 mixed phase with in-JVM quiet baselines, GC logs and traces (rows tagged fix6)
#   suite.sh <dataset> tier-p99-warm           the warm-up control of tier-p99 (README, "Tier p99 warm-up control: rule T21"): the four baseline arms (caps 2 and 8, tails 2000 and 500) after 150 untimed warm-up turns, 5 fresh JVMs each (rows tagged fix6w)
#   suite.sh <dataset> tier-layout             one big sealed segment plus a small one, full and split beam, and the size-ratio merge trigger against cap 1 under a paced insert stream (README, "Tier layout rules T17 to T20"): rows tagged fix7
#   suite.sh <dataset> filter                  filter pushdown (README, "Filter pushdown rules: T26 to T29"): an allowed-id predicate at selectivity 0.5 0.1 0.01 0.001 under random, range and clustered allow sets on the live and the sealed graph, the tier (default layout and cap 1), the flat exact scan and IVF, one JVM per arm through FilterBench (run-filter.sh); rows tagged fix9
#   suite.sh <dataset> yardstick-ivf           FAISS IVF flat, PQ, SQ8 and LanceDB IVF_PQ, IVF_HNSW_SQ with the fixed yardstick.py (quantizer reference, Lance partition count and warning, versions, affinity); no Java build
#   suite.sh <dataset> matched-jvector         jvector built with M=16 and beamWidth (efConstruction) 200, our graph tier's defaults; efSearch sweep as the base rows (tagged fix1)
#   suite.sh <dataset> matched-graph           our graph tier built with M=32 and efConstruction=100, jvector's (ArcadeDB) defaults; same efSearch sweep (tagged fix1)
#   suite.sh <dataset> flat-res | graph-res    the groups flat and graph at 100k with the resource columns (RSS split at three points; flat also disk bytes and reopen); flat: one JVM per row (tagged fix2)
#   suite.sh sift128m flat-1m | graph-1m | graph-sq8-1m   the same at 1M vectors (999,000 for dbpedia1536m, see amendment 2) (graph-1m: fp32 sweep and mixed; graph-sq8-1m: the sq8 sweep); datasets sift128m and dbpedia1536m (memory-mapped base); no tier or IVF group at 1M by design
#   suite.sh gt sift128m                       exact ground truth at 1M (the cache; run before flat-1m and graph-1m)
# dataset: sift128 | dbpedia768 | dbpedia1536. Queue lines pin cpus 8-11 (taskset by the runner); JVM heap 4g, cgroup 6G.
# PINNED=<sha12> suite.sh ...: the same groups against a pinned build of the tiervec repository sources (build-pinned.sh; no build, rows carry the column "sources", results in results-pinned-<sha12> unless OWNVEC_RESULTS is set).
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ds=${1:?dataset or gt}; grp=${2:?group}
# N, JVM heap and cgroup cap per group: 100000 vectors, 4g and 6G by default. The 1M groups (flat-1m, graph-1m) follow the sizing formula of the README ("Scale and resource rules"),
# whose numbers heap_formula.py prints; `uv run --no-project python -I heap_formula.py --check suite.sh` asserts that the DEFX and DEFM lines below equal the formula.
N=100000; DEFX=4g; DEFM=6G
case "$ds" in
  sift128m|dbpedia1536m)
    case "$grp" in flat-1m|graph-1m|graph-sq8-1m) N=1000000;; *) echo "suite.sh: $ds has only the groups flat-1m, graph-1m and graph-sq8-1m (no tier or IVF at 1M until T1 to T3 are read at 100k)" >&2; exit 2;; esac
    # amendment 2 (2026-11-09): dbpedia-openai3-1536-1000000 holds 999000 base rows (the 1M source minus its 1000 held-out queries), so dbpedia1536m uses all of them: N=999000, not 1000000
    if [ "$ds" = dbpedia1536m ]; then N=999000; fi ;;
  gt) case "$grp" in sift128m) N=1000000;; dbpedia1536m) N=999000;; esac ;;
  *) case "$grp" in flat-1m|graph-1m|graph-sq8-1m) echo "suite.sh: group $grp needs the dataset sift128m or dbpedia1536m" >&2; exit 2;; esac ;;
esac
case "$ds:$grp" in
  sift128m:flat-1m) DEFX=4g; DEFM=6G;;
  sift128m:graph-1m) DEFX=4g; DEFM=6G;;
  sift128m:graph-sq8-1m) DEFX=4g; DEFM=6G;;
  dbpedia1536m:flat-1m) DEFX=14g; DEFM=16G;;
  dbpedia1536m:graph-1m) DEFX=13g; DEFM=15G;;
  dbpedia1536m:graph-sq8-1m) DEFX=16g; DEFM=18G;;
  gt:dbpedia1536m) DEFX=4g; DEFM=12G;;
esac
# dbpedia1536m reads its base memory-mapped (--mmap 1): the 6.1 GB of float32 are not in the heap (README, amendment of the heap formula)
MMV=0
case "$ds:$grp" in dbpedia1536m:*|gt:dbpedia1536m) MMV=1;; esac
# dbpedia1536m graph-sq8-1m needs a 16g heap and an 18G cap: above the 16 GB the laptop's heavy lane allows (README, amendment). The mini plan sets OWNVEC_ALLOW_BIG=1.
if [ "$ds:$grp" = dbpedia1536m:graph-sq8-1m ]; then
  [ "${OWNVEC_ALLOW_BIG:-0}" = 1 ] || { echo "suite.sh: dbpedia1536m graph-sq8-1m needs JOB_MEM_GB 18, above the 16 GB laptop limit (README, amendment): run it on the mini with OWNVEC_ALLOW_BIG=1" >&2; exit 2; }
fi
export XMX=${XMX:-$DEFX} MEMMAX=${MEMMAX:-$DEFM} TIMEOUT=${TIMEOUT:-14400}
# every group starts from the CURRENT sources of all tiers: the harness classes are a copy built by build.sh, and a stale copy (compiled before a tier fix) once ran
# the flat groups into a kernel bug that was already fixed (2026-11-07 19:24). The compile takes seconds.
# PINNED=<sha12> (2026-11-08): run against a pinned build of the tiervec repository sources (build-pinned.sh, one directory per SHA) instead of compiling the harness copies: no build here, CLASSES, OWNVEC_SOURCES
# (the column "sources" of every row) and OWNVEC_RESULTS (default results-pinned-<sha12>, not the old results/) come from pinned-env.sh. PINNED unset or empty: the default path below, unchanged.
if [ -n "${PINNED:-}" ]; then . "$HERE/pinned-env.sh"; echo "suite.sh: PINNED=$PINNED classes=$CLASSES sources=$OWNVEC_SOURCES results=$OWNVEC_RESULTS (no build)" >&2
elif [ "$grp" != yardstick-ivf ]; then bash "$HERE/build.sh" > "${OWNVEC_BUILD_LOG:-/tmp/ownvec-suite-build.$$.log}" 2>&1 || { echo "suite.sh: build.sh failed, see ${OWNVEC_BUILD_LOG:-/tmp/ownvec-suite-build.$$.log}" >&2; cat "${OWNVEC_BUILD_LOG:-/tmp/ownvec-suite-build.$$.log}" >&2; exit 1; }; fi
NQ=1000   # N was set above: 100000, or 1000000 for the sift128m 1M groups and ground truth, or 999000 for dbpedia1536m (all rows of its directory)
if [ "$ds" = gt ]; then exec "$HERE/run.sh" gt --dataset "$grp" --n $N --nq $NQ --mmap $MMV; fi
C=(--dataset "$ds" --n $N --nq $NQ --mmap $MMV)
EF=10:20:50:100:200:400
case "$grp" in
  jvector)
    "$HERE/run.sh" recall "${C[@]}" --index jvector --sweep efSearch=$EF
    # the BQ sweep is the group jvector-bq now (rerankK decoupled from the beam). The first digest ran here: --ctor arm=bq --set efSearch=100 --sweep rerankFactor=1:5:10:50 (not on sift128); reproducible with --ctor arm=bq,rerankMode=legacy
    "$HERE/run.sh" mixed "${C[@]}" --index jvector --turns 500 --set efSearch=100 ;;
  flat)
    "$HERE/run.sh" recall "${C[@]}" --index flat --ctor quant=NONE --passes 3
    "$HERE/run.sh" recall "${C[@]}" --index flat --ctor quant=SQ8 --sweep rerankFactor=1:5:20:100:500
    "$HERE/run.sh" recall "${C[@]}" --index flat --ctor quant=BINARY --sweep rerankFactor=10:50:200:500
    "$HERE/run.sh" mixed "${C[@]}" --index flat --ctor quant=SQ8 --turns 500 ;;
  graph)
    "$HERE/run.sh" recall "${C[@]}" --index graph --sweep efSearch=20:50:100:200:400
    "$HERE/run.sh" recall "${C[@]}" --index graph --ctor sq8=true --sweep efSearch=20:50:100:200:400
    "$HERE/run.sh" mixed "${C[@]}" --index graph --turns 500 ;;
  yardstick)
    cd "$HERE"
    uv run --no-project --with numpy --with hnswlib --with faiss-cpu python -I yardstick.py --dataset "$ds" --n $N --libs hnswlib,faiss-hnsw,faiss-flat --M 16 --efc 200 --efs $EF
    uv run --no-project --with numpy --with hnswlib --with faiss-cpu python -I yardstick.py --dataset "$ds" --n $N --libs hnswlib,faiss-hnsw --M 32 --efc 100 --efs $EF
    uv run --no-project --with numpy --with faiss-cpu python -I yardstick.py --dataset "$ds" --n $N --libs faiss-ivfflat,faiss-ivfpq,faiss-ivfsq --nprobes 1:4:8:16:32:64
    uv run --no-project --with numpy --with lancedb python -I yardstick.py --dataset "$ds" --n $N --libs lancedb-ivfpq,lancedb-ivfhnswsq --nprobes 1:4:8:16:32:64 ;;
  ivf)
    # fix4 (README, "IVF rules", pre-registered before this re-run): setNprobe now reaches the index unchanged (the first pass clamped nprobe 1, 4 and 8 to k = 10), the sweep gains 2 and 128
    # (the first pass at 64 was short of recall 0.95 on dbpedia768 and dbpedia1536); the rows carry sweep_meaning. The yardstick FAISS and LanceDB nprobe lists are not touched.
    export OWNVEC_TAG=own-vector-20261107-fix4
    "$HERE/run.sh" recall "${C[@]}" --index ivf --sweep nprobe=1:2:4:8:16:32:64:128
    "$HERE/run.sh" mixed "${C[@]}" --index ivf --turns 500 ;;
  tier)
    "$HERE/run.sh" recall "${C[@]}" --index tier --sweep ef=50:100:200
    "$HERE/run.sh" mixed "${C[@]}" --index tier --turns 500
    "$HERE/run.sh" mixed "${C[@]}" --index tier --ctor tailLimit=500 --turns 500
    "$HERE/run.sh" mixed "${C[@]}" --index tier --ctor tailLimit=10000 --turns 500 ;;
  tier-diag)
    # fix3 (README, "Tier diagnosis rules T6 to T8", pre-registered before this group ran). One build per arm, ef is the search-time setter efSearch (the sweep key ef would rebuild per value).
    # The rows carry the tier_* columns (segments, segment sizes, tail, seals, merges: TieredIndex.stats()); the report below reads the rules T6 to T8 from them and marks a row VOID when its
    # segment count or tail is not the one its arm intended. TD: no size-triggered seal, no age seal, no merge, unthrottled builds; the shim then seals by hand (sealEvery), so S segments of n/S rows.
    export OWNVEC_TAG=own-vector-20261107-fix3
    EFD=20:50:100:200
    TD="tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0"
    "$HERE/run.sh" recall "${C[@]}" --index graph --sweep efSearch=20:50:100:200:400
    # control: the same graph searched in its sealed (compact) form, which is what a tier segment is; the plain graph tier rows search the live structure
    "$HERE/run.sh" recall "${C[@]}" --index graph --ctor sealed=true --sweep efSearch=20:50:100:200:400
    "$HERE/run.sh" recall "${C[@]}" --index tier --sweep efSearch=$EFD
    "$HERE/run.sh" recall "${C[@]}" --index tier --ctor mergeAll=true,mergeRatePerSec=0 --sweep efSearch=$EFD
    for S in 1 2 4 8 16 50; do
      "$HERE/run.sh" recall "${C[@]}" --index tier --ctor "$TD,sealEvery=$((N / S))" --sweep efSearch=$EFD
    done
    "$HERE/run.sh" recall "${C[@]}" --index tier --ctor "$TD,sealEvery=$((N - 2000)),noFinalSeal=true" --sweep efSearch=$EFD
    (cd "$HERE" && uv run --no-project python -I tier_diag_report.py --dataset "$ds" --n $N --out "$HERE/../../logs/tier-diag-$ds-report.md") || echo "suite.sh: tier_diag_report.py failed (the rows are in results/recall.jsonl)" >&2 ;;
  tier-policy)
    # fix5 (README, "Tier policy rules T9 to T12", pre-registered before this group ran). One build per recall arm, ef is the search-time setter efSearch. Rows carry tier_* columns (segments, sizes, tail, seals,
    # merges, write amplification); the report marks a row VOID when its segment count or tail is not the one its arm intended. Cap arms use mergeFan=2 (merge only as many of the smallest segments as
    # needed, so the layout ends with exactly CAP segments) and unthrottled merges (the layout is the same, the build is shorter); the default control is the plain default config (cap 8, fan 4, 50k/s merges).
    # TD: no size-triggered seal, no age seal, no merge, unthrottled builds; the shim then seals by hand (sealEvery), so the layout is exactly the one the knobs make (as in tier-diag).
    export OWNVEC_TAG=own-vector-20261107-fix5
    EFP=20:50:100:200
    TD="tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0"
    "$HERE/run.sh" recall "${C[@]}" --index graph --sweep efSearch=20:50:100:200:400:800
    "$HERE/run.sh" recall "${C[@]}" --index tier --sweep efSearch=$EFP
    for CAP in 1 2 3 4 8; do
      "$HERE/run.sh" recall "${C[@]}" --index tier --ctor "maxSegments=$CAP,mergeFan=2,mergeRatePerSec=0" --sweep efSearch=$EFP
    done
    # T11: the cap-2 shape built by forced seals (two segments of (n - T) / 2 rows, T rows left in the exact tail), tail 0 as the baseline, tail kernel fp32 and sq8 (tailQuant NONE or SQ8)
    "$HERE/run.sh" recall "${C[@]}" --index tier --ctor "$TD,sealEvery=$((N / 2))" --sweep efSearch=$EFP
    for K in fp32 sq8; do
      for T in 250 500 1000 2000; do
        "$HERE/run.sh" recall "${C[@]}" --index tier --ctor "$TD,sealEvery=$(((N - T) / 2)),noFinalSeal=true,tailKernel=$K" --sweep efSearch=$EFP
      done
    done
    # T12: the beam split by segment size (splitBeam=true) against the full beam in every segment, S = 4 and 8 forced segments
    for S in 4 8; do
      "$HERE/run.sh" recall "${C[@]}" --index tier --ctor "$TD,sealEvery=$((N / S))" --sweep efSearch=$EFP
      "$HERE/run.sh" recall "${C[@]}" --index tier --ctor "$TD,sealEvery=$((N / S)),splitBeam=true" --sweep efSearch=$EFP
    done
    # T10: the mixed workload (500 turns of 1 insert then 4 queries; and the heavier phase, 300 turns of 20 inserts then 4 queries) at caps 2, 4 (mergeFan 2) and 8 (the default config), tailLimit 2000 (default) and 500
    for CAP in 2 4 8; do
      for TL in 2000 500; do
        CT=""
        [ "$CAP" = 8 ] || CT="maxSegments=$CAP,mergeFan=2"
        [ "$TL" = 2000 ] || CT="${CT:+$CT,}tailLimit=$TL"
        CA=(); [ -z "$CT" ] || CA=(--ctor "$CT")
        "$HERE/run.sh" mixed "${C[@]}" --index tier ${CA[@]+"${CA[@]}"} --turns 500
        "$HERE/run.sh" mixed "${C[@]}" --index tier ${CA[@]+"${CA[@]}"} --turns 300 --insertsPerTurn 20
      done
    done
    (cd "$HERE" && uv run --no-project python -I tier_policy_report.py --dataset "$ds" --n $N --out "$HERE/../../logs/tier-policy-$ds-report.md") || echo "suite.sh: tier_policy_report.py failed (the rows are in results/recall.jsonl and results/mixed.jsonl)" >&2 ;;
  tier-p99)
    # fix6 (README, "Tier p99 under heavy inserts: rules T13 to T16", pre-registered before this group ran). Every arm is the heavy phase (300 turns x 20 inserts, 4 queries per turn) in 5 FRESH JVMs (P99_REPS, default 5);
    # --p99 1 adds the in-JVM quiet baselines (3000 timed queries before the inserts and again after the worker went idle), a trace file with one line per timed query, the task log (seal and merge start and end on the
    # harness clock), GC, JIT, CPU and allocation columns and the Config in force. The GC log is written by the JVM itself: the harness has no launcher flag for it, so JAVA_TOOL_OPTIONS (read by every JVM, no change of
    # run.sh) carries -Xlog:gc*,safepoint with the uptimenanos decorator and the arm's JVM flags; OWNVEC_GCLOG tells the harness the path for the row. CAP2 arms use mergeFan=2 as in tier-policy; the default arms keep the default config.
    # TDN: no size-triggered seal, no age seal, no merge, unthrottled; the shim seals by hand (sealEvery), so the base is two segments of n/2 rows and the heavy phase starts with an empty tail and nothing to run.
    # Throttle values (README): 0.5 and 0.25 of the unthrottled merge speed of the natural build in logs/tier-diag-<ds>-report.md (merged vectors per merge second), and 0.5 of its seal speed; checked by tier_p99_report.py --check.
    export OWNVEC_TAG=own-vector-20261107-fix6
    P99D=${OWNVEC_P99_DIR:-~/build-scratch/own-vector-20261107/p99}; mkdir -p "$P99D"
    REPS=${P99_REPS:-5}
    case "$ds" in
      sift128) MR1=8400; MR2=4200; SR1=13000;;
      dbpedia768) MR1=1300; MR2=630; SR1=2500;;
      *) echo "suite.sh: tier-p99 is defined for sift128 and dbpedia768 only" >&2; exit 2;;
    esac
    CAP2="maxSegments=2,mergeFan=2"
    TDN="tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0,sealEvery=$((N / 2))"
    p99arm() { # p99arm NAME "JVM flags" "ctor" [extra Bench args]
      local name=$1 jvm=$2 ctor=$3 rep gl tr; shift 3
      for rep in $(seq 1 "$REPS"); do
        gl="$P99D/$ds-$name-r$rep.gc.log"; tr="$P99D/$ds-$name-r$rep.trace.csv"
        CA=(); [ -z "$ctor" ] || CA=(--ctor "$ctor")
        OWNVEC_GCLOG="$gl" JAVA_TOOL_OPTIONS="-Xlog:gc*,safepoint:file=$gl:uptimenanos,tags:filecount=0 $jvm" \
          "$HERE/run.sh" mixed "${C[@]}" --index tier ${CA[@]+"${CA[@]}"} --turns 300 --insertsPerTurn 20 --p99 1 --arm "$name" --rep "$rep" --traceOut "$tr" "$@"
      done
    }
    # T13 baselines (cap 2 and the default cap 8, tailLimit 2000 and 500)
    p99arm c2t2000 "" "$CAP2"
    p99arm c2t500 "" "$CAP2,tailLimit=500"
    p99arm c8t2000 "" ""
    p99arm c8t500 "" "tailLimit=500"
    # T15 controls on cap 2: no maintenance, no index at all, build threads, merge throttle, seal throttle (tailLimit 2000: one seal, no merge), GC variants
    p99arm nomaint "" "$TDN"
    p99arm dry "" "$TDN" --dryInserts 1
    p99arm bt1 "" "$CAP2,tailLimit=500,buildThreads=1"
    p99arm bt2 "" "$CAP2,tailLimit=500,buildThreads=2"
    p99arm thr1 "" "$CAP2,tailLimit=500,mergeRatePerSec=$MR1"
    p99arm thr2 "" "$CAP2,tailLimit=500,mergeRatePerSec=$MR2"
    p99arm sthr "" "$CAP2,sealRate=$SR1"
    p99arm gcpar "-XX:+UseParallelGC" "$CAP2,tailLimit=500"
    p99arm nogc "-Xmn2g" "$CAP2,tailLimit=500"
    (cd "$HERE" && uv run --no-project python -I tier_p99_report.py --dataset "$ds" --out "$HERE/../../logs/tier-p99-$ds-report.md") || echo "suite.sh: tier_p99_report.py failed (the rows are in results/mixed.jsonl, traces and GC logs in $P99D)" >&2 ;;
  tier-p99-warm)
    # fix8 (README, "Tier p99 warm-up control: rule T21", pre-registered before this group ran). The heavy phase of tier-p99 (300 turns x 20 inserts, 4 queries per turn, in-JVM quiet baseline, trace, task log, GC log) after
    # WARM untimed turns of the same workload (--warmTurns, P99_WARM_TURNS, default 150: 20 inserts and 4 queries per turn, own RNG stream and ids), the tier settled before the timed loop starts. The quiet baseline is measured
    # BEFORE the warm-up, so the ratio keeps its denominator. Arms: the cap-2 and cap-8 baselines of tier-p99 at tail 2000 and 500, 5 FRESH JVMs each (P99_REPS); rows tagged fix6w, read against the fix6 rows of the same
    # dataset by tier_p99_warm_report.py. The helper is not called p99arm on purpose: tier_p99_report.py --check counts the p99arm lines of the group tier-p99.
    export OWNVEC_TAG=own-vector-20261107-fix6w
    P99D=${OWNVEC_P99_DIR:-~/build-scratch/own-vector-20261107/p99}; mkdir -p "$P99D"
    REPS=${P99_REPS:-5}; WARM=${P99_WARM_TURNS:-150}
    case "$ds" in sift128|dbpedia768) ;; *) echo "suite.sh: tier-p99-warm is defined for sift128 and dbpedia768 only" >&2; exit 2;; esac
    CAP2="maxSegments=2,mergeFan=2"
    warmarm() { # warmarm NAME "ctor" [extra Bench args]
      local name=$1 ctor=$2 rep gl tr; shift 2
      for rep in $(seq 1 "$REPS"); do
        gl="$P99D/$ds-$name-r$rep.gc.log"; tr="$P99D/$ds-$name-r$rep.trace.csv"
        CA=(); [ -z "$ctor" ] || CA=(--ctor "$ctor")
        OWNVEC_GCLOG="$gl" JAVA_TOOL_OPTIONS="-Xlog:gc*,safepoint:file=$gl:uptimenanos,tags:filecount=0" \
          "$HERE/run.sh" mixed "${C[@]}" --index tier ${CA[@]+"${CA[@]}"} --turns 300 --insertsPerTurn 20 --p99 1 --warmTurns "$WARM" --arm "$name" --rep "$rep" --traceOut "$tr" "$@"
      done
    }
    warmarm c2t2000-warm "$CAP2"
    warmarm c2t500-warm "$CAP2,tailLimit=500"
    warmarm c8t2000-warm ""
    warmarm c8t500-warm "tailLimit=500"
    (cd "$HERE" && uv run --no-project python -I tier_p99_warm_report.py --dataset "$ds" --out "$HERE/../../logs/tier-p99-warm-$ds-report.md") || echo "suite.sh: tier_p99_warm_report.py failed (the rows are in results/mixed.jsonl, traces and GC logs in $P99D)" >&2 ;;
  tier-layout)
    # fix7 (README, "Tier layout rules T17 to T20", pre-registered before this group ran). Q-A: one build per recall arm, ef is the search-time setter efSearch. The layout (n - m, m) is forced by the shim: sealEvery=n-m seals once
    # after the (n-m)-th add and the final sealNow() of build() seals the remaining m rows (TD: the worker never seals or merges); noFinalSeal=true leaves the m rows in the exact tail instead.
    # Q-B and Q-C: the mixed workload at a FIXED insert rate (--insertRate, inserts per second: a loop at full speed ends in under a second while a merge of 100k rows takes 10 to 60 s) with --p99 1 (in-JVM quiet
    # baseline, trace, task log), the base merged into ONE segment first (mergeAll=true) so every arm starts on [n], and the loop counters read after the worker settled (--loopStatsAfterSettle 1).
    # X arms: maxSegments=2,mergeFan=2 (one small segment next to the big one) plus mergeTriggerRatio=X; cap 1: maxSegments=1 (merge into the big segment at every seal). h = heavy phase (300 x 20), L = long phase
    # (3000 x 20; 5300 for X=0.25 so that 3 merges into the big segment happen). The long arms come last: a truncated run loses them first.
    export OWNVEC_TAG=own-vector-20261107-fix7
    LAYD=${OWNVEC_LAYOUT_DIR:-~/build-scratch/own-vector-20261107/layout}; mkdir -p "$LAYD"
    case "$ds" in
      sift128) RATE=400;;
      dbpedia768) RATE=100;;
      *) echo "suite.sh: tier-layout is defined for sift128 and dbpedia768 only" >&2; exit 2;;
    esac
    EFL=20:50:100:200
    TD="tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0"
    "$HERE/run.sh" recall "${C[@]}" --index graph --sweep efSearch=20:50:100:200:400:800
    for M in 250 500 2000 10000 50000; do
      "$HERE/run.sh" recall "${C[@]}" --index tier --ctor "$TD,sealEvery=$((N - M))" --sweep efSearch=$EFL
      "$HERE/run.sh" recall "${C[@]}" --index tier --ctor "$TD,sealEvery=$((N - M)),splitBeam=true" --sweep efSearch=$EFL
    done
    for M in 250 500 2000 10000; do
      "$HERE/run.sh" recall "${C[@]}" --index tier --ctor "$TD,sealEvery=$((N - M)),noFinalSeal=true" --sweep efSearch=$EFL
    done
    layarm() { # layarm NAME TURNS "ctor"
      local name=$1 turns=$2 ctor=$3
      "$HERE/run.sh" mixed "${C[@]}" --index tier --ctor "$ctor" --turns "$turns" --insertsPerTurn 20 --p99 1 --insertRate "$RATE" --settleMs 1800000 --loopStatsAfterSettle 1 --arm "$name" --rep 1 --traceOut "$LAYD/$ds-$name.trace.csv"
    }
    LB="mergeFan=2,mergeRatePerSec=0,mergeAll=true"
    for TL in 500 2000; do
      layarm "cap1-t$TL-h" 300 "maxSegments=1,$LB,tailLimit=$TL"
      for X in 0.02 0.05 0.10 0.25; do
        layarm "x$X-t$TL-h" 300 "maxSegments=2,$LB,mergeTriggerRatio=$X,tailLimit=$TL"
      done
    done
    for TL in 2000 500; do
      for X in 0.02 0.05 0.10 0.25; do
        LT=3000; [ "$X" != 0.25 ] || LT=5300
        layarm "x$X-t$TL-L" "$LT" "maxSegments=2,$LB,mergeTriggerRatio=$X,tailLimit=$TL"
      done
    done
    (cd "$HERE" && uv run --no-project python -I tier_layout_report.py --dataset "$ds" --n $N --out "$HERE/../../logs/tier-layout-$ds-report.md") || echo "suite.sh: tier_layout_report.py failed (the rows are in results/recall.jsonl and results/mixed.jsonl, traces in $LAYD)" >&2 ;;
  filter)
    # fix9 (README, "Filter pushdown rules: T26 to T29", pre-registered before this group ran). One JVM and one build per arm (FilterBench through run-filter.sh). Every arm answers the same cells: the unfiltered baseline, an allow-all
    # predicate, and 3 allow patterns (random ids, one contiguous id range, the ids nearest to one seeded centroid) x selectivity 0.5 0.1 0.01 0.001, at efSearch 50 and 100 for every cell and 200 only for the baselines and the cells
    # with selectivity <= 0.01 (IVF: nprobe 16 32 64 128), 1000 queries, one untimed warm pass and 3 timed passes (1 when the warm pass took more than 8 s), recall against the exact top 10 over the allowed set only (cached under GT_DIR/filter).
    # Arms: the live graph, the sealed graph, the tier at its default layout and at cap 1 (the cap_ctor of tier-policy), the flat exact scan, the IVF index. The path an index took is read from the predicate calls per query (FilterBench header).
    export OWNVEC_TAG=own-vector-20261107-fix9
    case "$ds" in sift128|dbpedia768) ;; *) echo "suite.sh: filter is defined for sift128 and dbpedia768 only" >&2; exit 2;; esac
    FB=("$HERE/run-filter.sh" "${C[@]}" --passes 3)
    "${FB[@]}" --index graph --skey efSearch --efs 50:100 --efLow 200
    "${FB[@]}" --index graph --ctor sealed=true --skey efSearch --efs 50:100 --efLow 200
    "${FB[@]}" --index tier --skey efSearch --efs 50:100 --efLow 200
    "${FB[@]}" --index tier --ctor "maxSegments=1,mergeFan=2,mergeRatePerSec=0" --skey efSearch --efs 50:100 --efLow 200
    "${FB[@]}" --index flat --ctor quant=NONE --skey none --efs 0
    "${FB[@]}" --index ivf --skey nprobe --efs 16:32:64:128
    (cd "$HERE" && uv run --no-project python -I filter_report.py --dataset "$ds" --n $N --out "$HERE/../../logs/filter-$ds-report.md") || echo "suite.sh: filter_report.py failed (the rows are in results/filter.jsonl)" >&2 ;;
  jvector-bq)
    # sift128 was skipped in the first digest because its 20k smoke row showed BQ recall 0.17 at rerankK = beam (sign bits on non-negative SIFT data), not because of runtime (the dbpedia768 jvector group, BQ included, took 4 minutes)
    export OWNVEC_TAG=own-vector-20261107-fix1
    "$HERE/run.sh" recall "${C[@]}" --index jvector --ctor arm=bq,rerankMode=k --set efSearch=100 --sweep rerankFactor=1:5:10:20:50:100 ;;
  yardstick-ivf)
    cd "$HERE"; rc=0
    uv run --no-project --with numpy --with faiss-cpu python -I yardstick.py --dataset "$ds" --n $N --libs faiss-ivfflat,faiss-ivfpq,faiss-ivfsq --nprobes 1:4:8:16:32:64 || rc=$?
    uv run --no-project --with numpy --with lancedb python -I yardstick.py --dataset "$ds" --n $N --libs lancedb-ivfpq,lancedb-ivfhnswsq --nprobes 1:4:8:16:32:64 || rc=$?
    exit $rc ;;
  matched-jvector)
    export OWNVEC_TAG=own-vector-20261107-fix1
    "$HERE/run.sh" recall "${C[@]}" --index jvector --ctor M=16,beamWidth=200 --sweep efSearch=$EF ;;
  matched-graph)
    export OWNVEC_TAG=own-vector-20261107-fix1
    "$HERE/run.sh" recall "${C[@]}" --index graph --ctor M=32,efConstruction=100 --sweep efSearch=$EF ;;
  flat-res|flat-1m)
    # fix2 (README, "Scale and resource rules"): the group flat with the resource columns, ONE JVM PER ROW so every row starts from a clean process (jvm_build_no 1); the rerankFactor values of the
    # group flat are rebuilds in one JVM and carry pages over. flat-res is the 100k set, flat-1m the 1M set (dataset sift128m or dbpedia1536m). Each recall row serializes the index, reloads it
    # into a fresh object and must reproduce its recall (rule S2, a mismatch fails the job). Rows carry the harness tag own-vector-20261107-fix2.
    export OWNVEC_TAG=own-vector-20261107-fix2
    "$HERE/run.sh" recall "${C[@]}" --index flat --ctor quant=NONE --passes 3
    for rf in 1 5 20 100 500; do "$HERE/run.sh" recall "${C[@]}" --index flat --ctor quant=SQ8,rerankFactor=$rf; done
    for rf in 10 50 200 500; do "$HERE/run.sh" recall "${C[@]}" --index flat --ctor quant=BINARY,rerankFactor=$rf; done
    "$HERE/run.sh" mixed "${C[@]}" --index flat --ctor quant=SQ8 --turns 500 ;;
  graph-res)
    # fix2: the group graph with the resource columns (the graph tier has no serialize/load: its disk and reopen fields are null with a reason). One build per process, efSearch is a search-time setter.
    export OWNVEC_TAG=own-vector-20261107-fix2
    "$HERE/run.sh" recall "${C[@]}" --index graph --sweep efSearch=20:50:100:200:400
    "$HERE/run.sh" recall "${C[@]}" --index graph --ctor sq8=true --sweep efSearch=20:50:100:200:400
    "$HERE/run.sh" mixed "${C[@]}" --index graph --turns 500 ;;
  graph-1m)
    # fix2 at 1M: the fp32 graph (efSearch sweep, then the mixed workload). The sq8 variant is its own group (graph-sq8-1m) because its heap is larger (README, amendment).
    export OWNVEC_TAG=own-vector-20261107-fix2
    "$HERE/run.sh" recall "${C[@]}" --index graph --sweep efSearch=20:50:100:200:400
    "$HERE/run.sh" mixed "${C[@]}" --index graph --turns 500 ;;
  graph-sq8-1m)
    # fix2 at 1M: the sq8=true graph, efSearch sweep (the fp32 graph and the mixed run are in graph-1m).
    export OWNVEC_TAG=own-vector-20261107-fix2
    "$HERE/run.sh" recall "${C[@]}" --index graph --ctor sq8=true --sweep efSearch=20:50:100:200:400 ;;
  *) echo "unknown group $grp" >&2; exit 2 ;;
esac
