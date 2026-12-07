#!/usr/bin/env bash
# rust-smoke.sh [dataset ...]: the measurement driver of the Rust smoke test (README, "Rust smoke: rule T22"); one queue line, both datasets by default.
#   dataset: sift128 | dbpedia768 (100k vectors, 1000 queries, ef 50 and 100), the packed graph of the ladder ($B/<dataset>.pack; built here with
#            `Ladder pack` only when it does not exist yet, the build is deterministic and the rows carry its fingerprint fp)
#   arms (all vec flavor, every one a FRESH JVM, REPS repetitions, arm order rotated by repetition):
#     L1 (Java layout), L3p L3b L4 (C library), L3pr L3br L4r (Rust library); the C and Rust arms run through the same launcher (LadderRs) so the
#     measurement code is one code path. WITH_SCALAR=1 adds L4 and L4r with the scalar libraries. WITH_L0=1 adds L0 (one graph build per JVM; by default
#     L0 and the best Java rung come from the ladder rows when they exist, see the report).
# env: REPS (5), EFS (50:100), XMX (4g), MEMMAX (6G), TIMEOUT (seconds per JVM, 3600), OWNVEC_RESULTS (results root), RESDIR (reuse a result dir).
# Everything runs under the queue's cpu pinning (cores 8-11 by the line's cpus field); nothing here pins or starts a second timed thing.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
JDK=~/build-scratch/exact-scan-micro-20261106/jdk25
B=~/build-scratch/own-vector-20261107/ladder
CP="$B/classes-rs:$B/classes"
datasets=("$@"); [ "${#datasets[@]}" -gt 0 ] || datasets=(sift128 dbpedia768)
REPS="${REPS:-5}"; EFS="${EFS:-50:100}"; N=100000; NQ=1000
RES_ROOT="${OWNVEC_RESULTS:-~/build-scratch/own-vector-20261107/results}"
RESDIR="${RESDIR:-$RES_ROOT/rust-smoke-$(date +%Y%m%d-%H%M%S)}"
mkdir -p "$RESDIR" "$ROOT/logs" || exit 1
VEC="$B/native/libladder_vec.so"; SCA="$B/native/libladder_scalar.so"
RSV="$B/native/libladder_rs_vec.so"; RSS="$B/native/libladder_rs_scalar.so"
echo "rust-smoke.sh ${datasets[*]}  RESDIR $RESDIR  REPS $REPS  EFS $EFS"

# every run starts from the CURRENT sources (C libraries, classes, Rust libraries, launcher classes)
bash "$HERE/build.sh" > "$RESDIR/build.log" 2>&1 || { echo "rust-smoke.sh: build.sh failed, see $RESDIR/build.log" >&2; cat "$RESDIR/build.log" >&2; exit 1; }
bash "$HERE/build-rust.sh" > "$RESDIR/build-rust.log" 2>&1 || { echo "rust-smoke.sh: build-rust.sh failed, see $RESDIR/build-rust.log" >&2; cat "$RESDIR/build-rust.log" >&2; exit 1; }
tail -3 "$RESDIR/build.log"; tail -6 "$RESDIR/build-rust.log"

fails=0
lad() { # lad <main class> [-Dprop ...] -- <args>   one fresh JVM, memory-capped scope, timeout
  local cls="$1"; shift
  local props=()
  while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do props+=("$1"); shift; done
  shift
  systemd-run --user --scope -p MemoryMax="${MEMMAX:-6G}" -p MemorySwapMax=0 timeout "${TIMEOUT:-3600}" "$JDK/bin/java" \
    --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Xmx"${XMX:-4g}" ${props[@]+"${props[@]}"} -cp "$CP" "$cls" "$@"
}

# arm:flavor:lib   lib: - none (Java), C C vec library, R Rust vec library, CS C scalar library, RS Rust scalar library
ARMS=("L1:vec:-" "L3p:vec:C" "L3pr:vec:R" "L3b:vec:C" "L3br:vec:R" "L4:vec:C" "L4r:vec:R")
[ "${WITH_SCALAR:-0}" = 1 ] && ARMS+=("L4:scalar:CS" "L4r:scalar:RS")
[ "${WITH_L0:-0}" = 1 ] && ARMS+=("L0:vec:-")
na=${#ARMS[@]}

for ds in "${datasets[@]}"; do
  PACK="$B/$ds.pack"
  if [ ! -f "$PACK" ]; then
    echo "== pack $ds $(date +%H:%M:%S)"
    lad com.humemai.vec.Ladder -- pack --dataset "$ds" --n "$N" --nq "$NQ" --out "$PACK" --results "$RESDIR/pack.jsonl" > "$RESDIR/pack-$ds.out" 2> "$RESDIR/pack-$ds.err" \
      || { echo "FAILED: pack $ds (see $RESDIR/pack-$ds.err)"; exit 1; }
    cat "$RESDIR/pack-$ds.out"
  else
    echo "== pack $ds exists: $PACK"
  fi
  for rep in $(seq 1 "$REPS"); do
    off=$(( (rep - 1) * 5 % na ))
    for ((k = 0; k < na; k++)); do
      idx=$(( (k + off) % na ))
      e="${ARMS[$idx]}"
      arm="${e%%:*}"; rest="${e#*:}"; flavor="${rest%%:*}"; nat="${rest#*:}"
      props=()
      case "$nat" in
        C) props=("-Dladder.lib=$VEC") ;;
        R) props=("-Dladder.lib=$RSV") ;;
        CS) props=("-Dladder.lib=$SCA") ;;
        RS) props=("-Dladder.lib=$RSS") ;;
      esac
      cls=com.humemai.vec.LadderRs; [ "$arm" = L0 ] && cls=com.humemai.vec.Ladder
      echo "== $ds rep $rep arm $arm/$flavor $(date +%H:%M:%S)"
      lad "$cls" ${props[@]+"${props[@]}"} -- run --dataset "$ds" --n "$N" --nq "$NQ" --arm "$arm" --flavor "$flavor" --pack "$PACK" --rep "$rep" --efs "$EFS" \
        --results "$RESDIR/ladder.jsonl" --ids "$RESDIR/ids" > "$RESDIR/out-$ds-$arm-$flavor-$rep.log" 2> "$RESDIR/err-$ds-$arm-$flavor-$rep.log" \
        || { echo "FAILED: $ds $arm/$flavor rep $rep (see $RESDIR/err-$ds-$arm-$flavor-$rep.log)"; fails=$((fails + 1)); }
    done
  done
done

echo "== report $(date +%H:%M:%S)"
( cd "$HERE" && uv run --no-project python -I rust_smoke_report.py --dir "$RESDIR" --reps "$REPS" --out "$ROOT/logs/rust-smoke-report.md" ) > "$RESDIR/report.log" 2>&1 \
  || { echo "rust_smoke_report.py failed, see $RESDIR/report.log"; fails=$((fails + 1)); }
tail -80 "$RESDIR/report.log"
echo "RUST SMOKE DONE failures=$fails results=$RESDIR"
[ "$fails" -eq 0 ]
