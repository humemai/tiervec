#!/usr/bin/env bash
# Prefetch in the layer-0 graph walk, by segment size (humemai/tiervec#607, draft PR #609). The Worker starts it as `bash ./run_ab.sh` with OUT=<claim>:
#   build   clone the repository at COMMIT into the kit's own work folder and cargo build --release the example prefetch607: minutes, untimed
#   smoke   2,000 random rows, both walks, 3 rounds of 100 queries; rows must come out (heat check only when the Worker gave HUMEMOPS_RUN_SAMPLES)
#   ab      the timed claim: cells random 2k, 20k, 100k, 1M and real (Cohere wiki) 100k, 1M, each for the sq8 and the fp32 walk, KIT_ROUNDS rounds
# One cell = one process of the example: it builds one sealed segment in memory, then alternates prefetch on and off per round (order alternating),
# one search thread, asserts equal hits (id and score bits) in every round, prints one ROUND line per round and a SUMMARY with median and quartiles.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
OUT="${OUT:?OUT names the claim}"
export PATH="$HOME/.local/bin:$PATH"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: rebuild the folder, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
COMMIT="$(cat COMMIT)"
CARGO="$HOME/.cargo/bin/cargo"
SRC="$KIT_WORK/src"; BIN="$KIT_WORK/target/release/examples/prefetch607"
mkdir -p "$OUT" "$KIT_WORK"
echo "COMMIT $COMMIT (head of perf/607-prefetch that the kit pins)"
if [ "$OUT" = build ]; then
  rm -rf "$SRC" "$KIT_WORK/target"
  git clone --quiet "$KIT_REPO" "$SRC" > "$OUT/clone.log" 2>&1
  git -C "$SRC" checkout --quiet --detach "$COMMIT"
  [ "$(git -C "$SRC" rev-parse HEAD)" = "$COMMIT" ] || { echo "checkout is not $COMMIT" >&2; exit 2; }
  { (cd "$SRC/rust" && "$CARGO" --version); (cd "$SRC/rust" && rustc --version) 2>/dev/null || true; git -C "$SRC" log -1 --format='%H %s'; } > "$OUT/versions.txt" 2>&1
  ( cd "$SRC/rust" && CARGO_TARGET_DIR="$KIT_WORK/target" "$CARGO" build --release --locked --example prefetch607 ) > "$OUT/cargo.log" 2>&1
  [ -x "$BIN" ] || { echo "no $BIN after the build" >&2; exit 2; }
  echo "built $BIN"
  exit 0
fi
[ -x "$BIN" ] || { echo "run the claim build first (no $BIN)" >&2; exit 2; }
[ "$(git -C "$SRC" rev-parse HEAD)" = "$COMMIT" ] || { echo "the build is not of $COMMIT: run build again" >&2; exit 2; }
SAMPLES="${HUMEMOPS_RUN_SAMPLES:-}"
ROUNDS="$KIT_ROUNDS"; QUERIES="$KIT_QUERIES"
case "$OUT" in
  smoke) CELLS="rand-2k-sq8 rand-2k-fp32"; ROUNDS=3; QUERIES=100; export KIT_ROUNDS=3 ;;
  ab)
    [ -n "$SAMPLES" ] || { echo "the Worker did not give HUMEMOPS_RUN_SAMPLES (a timed claim never starts without a heat check)" >&2; exit 2; }
    CELLS=""
    for sz in 2k 20k 100k 1m; do for m in sq8 fp32; do CELLS="$CELLS rand-$sz-$m"; done; done
    for sz in 100k 1m; do for m in sq8 fp32; do CELLS="$CELLS real-$sz-$m"; done; done ;;
  *) echo "unknown claim OUT=$OUT" >&2; exit 2 ;;
esac
THREADS="$(nproc)"   # the build uses the cores the Worker gave; the searches use one thread
{ echo "host=$(hostname)"; echo "date=$(date -u +%FT%TZ)"; echo "nproc=$THREADS"; free -b | sed -n 2p; echo "rounds=$ROUNDS queries=$QUERIES ef=$KIT_EF seed=$KIT_SEED"; } > "$OUT/env.txt"
mkdir -p "$OUT/cells"
for CELL in $CELLS; do
  IFS=- read -r KIND SZ MODE <<< "$CELL"
  case "$SZ" in 2k) ROWS=2000 ;; 20k) ROWS=20000 ;; 100k) ROWS=100000 ;; 1m) ROWS=1000000 ;; esac
  ARGS=(--rows "$ROWS" --dim "$KIT_DIM" --mode "$MODE" --queries "$QUERIES" --rounds "$ROUNDS" --ef "$KIT_EF" --seed "$KIT_SEED" --threads "$THREADS")
  if [ "$KIND" = real ]; then ARGS+=(--data "$KIT_DATA/wikipedia_base_prefix1M.bin" --queries-file "$KIT_DATA/wikipedia_query.bin"); fi
  C="$OUT/cells/$CELL"
  if [ -s "$C/COUNTING" ]; then echo "CELL $CELL already done: $(cat "$C/COUNTING")"; continue; fi
  COUNTING=""
  for ATT in $(seq 1 $((KIT_MAX_REPEATS + 1))); do
    A="$C/attempt-$ATT"; rm -rf "$A"; mkdir -p "$A"
    echo "CELL $CELL attempt $ATT of at most $((KIT_MAX_REPEATS + 1)) (heat rule)"
    "$BIN" "${ARGS[@]}" 2>&1 | tee "$A/run.log"   # exit status: pipefail; equal hits are asserted inside, a difference fails the claim
    S="$(sed -n 's/^ROUNDS epoch_start //p' "$A/run.log")"; E="$(sed -n 's/^ROUNDS epoch_end //p' "$A/run.log")"
    [ -n "$S" ] && [ -n "$E" ] || { echo "no round window in $A/run.log" >&2; exit 2; }
    hv=""; hrc=0
    if [ -z "$SAMPLES" ]; then hv="HEAT verdict=no-samples reason=no-samples-file-given (smoke)"; hrc=3; else
      for _ in 1 2 3; do   # samples come about a minute apart: wait up to 3 minutes for one after the end
        hrc=0; hv="$(uv run --no-project python -I ./heat_window.py "$S" "$E" "$SAMPLES")" || hrc=$?
        [ "$hrc" -ne 3 ] && break
        sleep 70
      done
    fi
    echo "$hv"; echo "$hv" > "$A/heat.txt"
    if [ "$hrc" -eq 1 ]; then echo "$CELL attempt $ATT is invalid: throttled while its rounds ran"; continue; fi
    if [ "$hrc" -eq 3 ] && [ "$OUT" = ab ]; then echo "$CELL attempt $ATT is undecided (no heat verdict): not counted"; continue; fi   # only smoke may count without a verdict
    [ "$hrc" -eq 0 ] || [ "$hrc" -eq 3 ] || { echo "heat_window.py failed rc=$hrc" >&2; exit 2; }
    COUNTING="attempt-$ATT"; break
  done
  if [ -z "$COUNTING" ]; then COUNTING="not decided because of heat: all $((KIT_MAX_REPEATS + 1)) attempts throttled or without a heat verdict"; fi
  echo "$COUNTING" > "$C/COUNTING"
done
uv run --no-project python -I ./report.py "$OUT" > "$OUT/report.md" || { cat "$OUT/report.md"; echo "claim $OUT finished with invalid or undecided cells" >&2; exit 3; }
cat "$OUT/report.md"
echo "claim $OUT finished"
