#!/usr/bin/env bash
# ladder.sh <dataset> [group ...]: the measurement driver of the ladder (README, 2026-11-07 section), one queue line per dataset.
#   dataset: sift128 | dbpedia768 (100k vectors, 1000 queries, ef 50 and 100)
#   groups (default: pack arms ffm yardstick; the report is always written at the end):
#     pack       build the graph natively once and write the packed file (Ladder pack); every arm except L0 loads it
#     arms       REPS (5) repetitions of every arm, each a FRESH JVM, arm order rotated by repetition
#     ffm        REPS fresh JVMs per library and call mode: cost of empty downcalls and of the real kernels at this dimension
#     yardstick  REPS fresh Python processes: hnswlib and FAISS HNSW (M=16, efConstruction=200, same ef), plus the Python call floor (pyoverhead.py)
# env: REPS (5), EFS (50:100), XMX (4g), MEMMAX (6G), TIMEOUT (seconds per JVM, 3600), OWNVEC_RESULTS (results root), RESDIR (reuse an existing result dir).
# Everything runs under the queue's cpu pinning (cores 8-11 by the line's cpus field); nothing here pins or starts a second timed thing.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
JDK=~/build-scratch/exact-scan-micro-20261106/jdk25
B=~/build-scratch/own-vector-20261107/ladder
CP="$B/classes"
ds="${1:?dataset: sift128 or dbpedia768}"; shift
case "$ds" in sift128) DIM=128;; dbpedia768) DIM=768;; *) echo "unknown dataset $ds" >&2; exit 2;; esac
groups=("$@"); [ "${#groups[@]}" -gt 0 ] || groups=(pack arms ffm yardstick)
REPS="${REPS:-5}"; EFS="${EFS:-50:100}"; N=100000; NQ=1000
RES_ROOT="${OWNVEC_RESULTS:-~/build-scratch/own-vector-20261107/results}"
RESDIR="${RESDIR:-$RES_ROOT/ladder-$ds-$(date +%Y%m%d-%H%M%S)}"
mkdir -p "$RESDIR" "$ROOT/logs" || exit 1
PACK="$B/$ds.pack"
VEC="$B/native/libladder_vec.so"; SCA="$B/native/libladder_scalar.so"
echo "ladder.sh $ds groups: ${groups[*]}  RESDIR $RESDIR  REPS $REPS  EFS $EFS"

# every run starts from the CURRENT sources (a stale class copy once ran into an already fixed bug)
bash "$HERE/build.sh" > "$RESDIR/build.log" 2>&1 || { echo "ladder.sh: build.sh failed, see $RESDIR/build.log" >&2; cat "$RESDIR/build.log" >&2; exit 1; }
tail -3 "$RESDIR/build.log"

fails=0
lad() { # lad [-Dprop ...] -- <Ladder args>   one fresh JVM, memory-capped scope, timeout
  local props=()
  while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do props+=("$1"); shift; done
  shift
  systemd-run --user --scope -p MemoryMax="${MEMMAX:-6G}" -p MemorySwapMax=0 timeout "${TIMEOUT:-3600}" "$JDK/bin/java" \
    --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Xmx"${XMX:-4g}" ${props[@]+"${props[@]}"} -cp "$CP" com.humemai.vec.Ladder "$@"
}

in_groups() { local g; for g in "${groups[@]}"; do [ "$g" = "$1" ] && return 0; done; return 1; }

if in_groups pack; then
  echo "== pack $(date +%H:%M:%S)"
  lad -- pack --dataset "$ds" --n "$N" --nq "$NQ" --out "$PACK" --results "$RESDIR/pack.jsonl" > "$RESDIR/pack.out" 2> "$RESDIR/pack.err" || { echo "FAILED: pack (see $RESDIR/pack.err)"; exit 1; }
  cat "$RESDIR/pack.out"
fi

if in_groups arms; then
  [ -f "$PACK" ] || { echo "no pack file $PACK (run the pack group first)"; exit 1; }
  # arm:flavor:native   native: - none (Java), V vec library, S scalar library, VN vec library with ordinary downcalls
  ARMS=("L0:vec:-" "L1:vec:-" "L1:scalar:-" "L2:vec:-" "L2:scalar:-" "L2w:vec:-" "L3p:vec:V" "L3p:scalar:S" "L3b:vec:V" "L3b:scalar:S"
        "L3pn:vec:VN" "L3bn:vec:VN" "L4:vec:V" "L4:scalar:S")
  na=${#ARMS[@]}
  for rep in $(seq 1 "$REPS"); do
    off=$(( (rep - 1) * 5 % na ))
    for ((k = 0; k < na; k++)); do
      idx=$(( (k + off) % na ))
      e="${ARMS[$idx]}"
      arm="${e%%:*}"; rest="${e#*:}"; flavor="${rest%%:*}"; nat="${rest#*:}"
      props=()
      case "$nat" in
        V) props=("-Dladder.lib=$VEC") ;;
        S) props=("-Dladder.lib=$SCA") ;;
        VN) props=("-Dladder.lib=$VEC" "-Dladder.critical=false") ;;
      esac
      echo "== rep $rep arm $arm/$flavor $(date +%H:%M:%S)"
      lad ${props[@]+"${props[@]}"} -- run --dataset "$ds" --n "$N" --nq "$NQ" --arm "$arm" --flavor "$flavor" --pack "$PACK" --rep "$rep" --efs "$EFS" \
        --results "$RESDIR/ladder.jsonl" > "$RESDIR/out-$arm-$flavor-$rep.log" 2> "$RESDIR/err-$arm-$flavor-$rep.log" || { echo "FAILED: $arm/$flavor rep $rep (see $RESDIR/err-$arm-$flavor-$rep.log)"; fails=$((fails + 1)); }
    done
  done
fi

if in_groups ffm; then
  for rep in $(seq 1 "$REPS"); do
    for cfg in "vec:true" "vec:false" "scalar:true"; do
      fl="${cfg%%:*}"; crit="${cfg#*:}"
      lib="$VEC"; [ "$fl" = scalar ] && lib="$SCA"
      echo "== ffm rep $rep $fl critical=$crit $(date +%H:%M:%S)"
      lad "-Dladder.lib=$lib" "-Dladder.critical=$crit" -- ffm --dim "$DIM" --rep "$rep" --results "$RESDIR/ffm.jsonl" \
        > "$RESDIR/out-ffm-$fl-$crit-$rep.log" 2> "$RESDIR/err-ffm-$fl-$crit-$rep.log" || { echo "FAILED: ffm $fl $crit rep $rep"; fails=$((fails + 1)); }
    done
  done
fi

if in_groups yardstick; then
  for rep in $(seq 1 "$REPS"); do
    echo "== yardstick rep $rep $(date +%H:%M:%S)"
    ( cd "$ROOT/src/harness" && OWNVEC_RESULTS="$RESDIR" timeout "${TIMEOUT:-3600}" uv run --no-project --with numpy --with hnswlib --with faiss-cpu python -I yardstick.py \
        --dataset "$ds" --n "$N" --libs hnswlib,faiss-hnsw --M 16 --efc 200 --efs "$EFS" --passes 5 --results "$RESDIR/yardstick.jsonl" ) \
      > "$RESDIR/out-yardstick-$rep.log" 2> "$RESDIR/err-yardstick-$rep.log" || { echo "FAILED: yardstick rep $rep"; fails=$((fails + 1)); }
  done
  for rep in $(seq 1 "$REPS"); do
    ( cd "$HERE" && timeout 900 uv run --no-project --with numpy --with hnswlib python -I pyoverhead.py --dim "$DIM" --rep "$rep" --results "$RESDIR/pyoverhead.jsonl" ) \
      > "$RESDIR/out-pyoverhead-$rep.log" 2> "$RESDIR/err-pyoverhead-$rep.log" || { echo "FAILED: pyoverhead rep $rep"; fails=$((fails + 1)); }
  done
fi

echo "== report $(date +%H:%M:%S)"
( cd "$HERE" && uv run --no-project python -I report.py --dir "$RESDIR" --reps "$REPS" --out "$ROOT/logs/ladder-$ds-report.md" ) > "$RESDIR/report.log" 2>&1 \
  || { echo "report.py failed, see $RESDIR/report.log"; fails=$((fails + 1)); }
cat "$RESDIR/report.log" | tail -60
echo "LADDER DONE $ds failures=$fails results=$RESDIR"
[ "$fails" -eq 0 ]
