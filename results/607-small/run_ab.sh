#!/usr/bin/env bash
# Prefetch in the layer-0 graph walk, by segment size (humemai/tiervec#607, PR #609). The Worker starts it as `bash ./run_ab.sh` with OUT=<claim>:
#   OUT=build      clone the repository at COMMIT into the kit's own work folder and cargo build --release the example prefetch607 (untimed, one shared step)
#   OUT=smoke      rand-2k, sq8 and fp32, 3 rounds of 100 queries; rows must come out (untimed)
#   OUT=<cell>     one cell, `<kind>-<size>-<mode>`: kind rand|real, size 2k 5k 10k 20k 100k 1m (real: 100k 1m), mode sq8|fp32; KIT_ROUNDS rounds
# One cell = one process of the example: it builds one sealed segment in memory, then alternates prefetch on and off per round (order alternating),
# one search thread, asserts equal hits (id and score bits) in every round, prints one ROUND line per round and a SUMMARY with median and quartiles.
# Cells run beside other jobs: nothing here needs the host to be quiet. Host load, throttling and peak memory are recorded as description.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
OUT="${OUT:?OUT names the claim}"
export PATH="$HOME/.local/bin:$PATH"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: rebuild the folder, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
COMMIT="$(cat COMMIT)"
CARGO="$HOME/.cargo/bin/cargo"
mkdir -p "$KIT_WORK" && KIT_WORK="$(cd "$KIT_WORK" && pwd)"   # absolute: cargo runs from inside the clone
SRC="$KIT_WORK/src"; BIN="$KIT_WORK/target/release/examples/prefetch607"
mkdir -p "$OUT" "$KIT_WORK"
# threads of the untimed segment build: the cores the claim declares (HUMEM_HOST_CPU, rounded up; `all` or unset: at most 4); the walks use one thread
case "${HUMEM_HOST_CPU:-}" in
  ''|all) THREADS="$(nproc)"; [ "$THREADS" -le 4 ] || THREADS=4 ;;
  *) THREADS="$(awk -v c="$HUMEM_HOST_CPU" 'BEGIN{t=int(c); if (t<c) t++; if (t<1) t=1; print t}')" ;;
esac
echo "COMMIT $COMMIT (head of perf/607-prefetch that the kit pins), build threads $THREADS"
exec 9>"$KIT_WORK/.build.lock"
if [ "$OUT" = build ]; then
  flock -x 9   # waits for every running cell (they hold the shared lock) and for another build
  if [ "$(cat "$KIT_WORK/BUILT" 2>/dev/null || true)" = "$COMMIT" ] && [ -x "$BIN" ]; then echo "already built $BIN"; exit 0; fi
  rm -rf "$SRC" "$KIT_WORK/target" "$KIT_WORK/BUILT"
  git clone --quiet "$KIT_REPO" "$SRC" > "$OUT/clone.log" 2>&1
  git -C "$SRC" checkout --quiet --detach "$COMMIT"
  [ "$(git -C "$SRC" rev-parse HEAD)" = "$COMMIT" ] || { echo "checkout is not $COMMIT" >&2; exit 2; }
  { (cd "$SRC/rust" && "$CARGO" --version); git -C "$SRC" log -1 --format='%H %s'; } > "$OUT/versions.txt" 2>&1
  ( cd "$SRC/rust" && CARGO_TARGET_DIR="$KIT_WORK/target" "$CARGO" build --release --locked --example prefetch607 ) > "$OUT/cargo.log" 2>&1
  [ -x "$BIN" ] || { echo "no $BIN after the build" >&2; exit 2; }
  printf '%s\n' "$COMMIT" > "$KIT_WORK/BUILT"
  echo "built $BIN"
  exit 0
fi
flock -s -w 7200 9   # held to the end of this process: no build starts under a running cell
[ "$(cat "$KIT_WORK/BUILT" 2>/dev/null || true)" = "$COMMIT" ] && [ -x "$BIN" ] || { echo "run the claim build first (no build of $COMMIT in $KIT_WORK)" >&2; exit 2; }
SAMPLES="${HUMEMOPS_RUN_SAMPLES:-}"
loadavg() { cut -d' ' -f1 /proc/loadavg; }

# run_cell CELL DIR ROUNDS QUERIES: one process of the example; log, load, throttle description and peak memory go into DIR
run_cell() {
  local CELL="$1" D="$2" ROUNDS="$3" QUERIES="$4" KIND SZ MODE ROWS
  IFS=- read -r KIND SZ MODE <<< "$CELL"
  case "$SZ" in 2k) ROWS=2000 ;; 5k) ROWS=5000 ;; 10k) ROWS=10000 ;; 20k) ROWS=20000 ;; 100k) ROWS=100000 ;; 1m) ROWS=1000000 ;; *) echo "unknown cell $CELL" >&2; exit 2 ;; esac
  case "$MODE" in sq8|fp32) ;; *) echo "unknown cell $CELL" >&2; exit 2 ;; esac
  local ARGS=(--rows "$ROWS" --dim "$KIT_DIM" --mode "$MODE" --queries "$QUERIES" --rounds "$ROUNDS" --ef "$KIT_EF" --seed "$KIT_SEED" --threads "$THREADS")
  case "$KIND" in
    rand) ;;
    real)
      [ -s "$KIT_DATA/wikipedia_base_prefix1M.bin" ] && [ -s "$KIT_DATA/wikipedia_query.bin" ] || { echo "real cells need KIT_DATA with wikipedia_base_prefix1M.bin and wikipedia_query.bin (KIT_DATA='$KIT_DATA')" >&2; exit 2; }
      ARGS+=(--data "$KIT_DATA/wikipedia_base_prefix1M.bin" --queries-file "$KIT_DATA/wikipedia_query.bin") ;;
    *) echo "unknown cell $CELL" >&2; exit 2 ;;
  esac
  mkdir -p "$D"
  local L0; L0="$(loadavg)"
  /usr/bin/time -f '%M' -o "$D/maxrss_kb" "$BIN" "${ARGS[@]}" 2>&1 | tee "$D/run.log"   # pipefail: equal hits are asserted inside, a difference fails the claim
  echo "$(( ($(cat "$D/maxrss_kb") + 1023) / 1024 ))" > "$D/maxrss_mb.txt"
  echo "$L0/$(loadavg) of $(nproc) cores" > "$D/load.txt"
  local S E
  S="$(sed -n 's/^ROUNDS epoch_start //p' "$D/run.log")"; E="$(sed -n 's/^ROUNDS epoch_end //p' "$D/run.log")"
  [ -n "$S" ] && [ -n "$E" ] || { echo "no round window in $D/run.log" >&2; exit 2; }
  if [ -n "$SAMPLES" ]; then uv run --no-project python -I ./heat_window.py "$S" "$E" "$SAMPLES" > "$D/heat.txt" || echo "heat: failed" > "$D/heat.txt"
  else echo "none" > "$D/heat.txt"; fi
  { echo "host=$(hostname)"; echo "date=$(date -u +%FT%TZ)"; echo "nproc=$(nproc)"; free -b | sed -n 2p; echo "HUMEM_HOST_CPU=${HUMEM_HOST_CPU:-} HUMEM_HOST_MEMORY_GB=${HUMEM_HOST_MEMORY_GB:-}"
    echo "cell=$CELL rounds=$ROUNDS queries=$QUERIES ef=$KIT_EF seed=$KIT_SEED build_threads=$THREADS"; } > "$D/env.txt"
}

case "$OUT" in
  smoke)
    for CELL in rand-2k-sq8 rand-2k-fp32; do run_cell "$CELL" "$OUT/$CELL" 3 100; done
    KIT_ROUNDS=3 uv run --no-project python -I ./report.py "$OUT/rand-2k-sq8" "$OUT/rand-2k-fp32" > "$OUT/report.md" || { cat "$OUT/report.md"; echo "smoke: invalid cell" >&2; exit 3; }
    ;;
  *)
    if [ -e "$OUT/DONE" ]; then echo "cell $OUT already done"; cat "$OUT/report.md"; exit 0; fi   # resume: delete the folder to rerun
    run_cell "$(basename "$OUT")" "$OUT" "$KIT_ROUNDS" "$KIT_QUERIES"
    uv run --no-project python -I ./report.py "$OUT" > "$OUT/report.md" || { cat "$OUT/report.md"; echo "cell $OUT is invalid" >&2; exit 3; }
    touch "$OUT/DONE"
    ;;
esac
cat "$OUT/report.md"
echo "claim $OUT finished"
