#!/usr/bin/env bash
# Timed A/B of hardTailFactor 2, 4 and 8 (humemai/tiervec#645). The Worker starts it as `bash ./run_ab.sh` with OUT=<claim>:
#   build   cargo build --release --locked --example churn645 of src/rust (untimed)
#   smoke   all three arms at a tenth of the size, 2 rounds; every arm must print scored rows (untimed, never a result)
#   ab      a timed claim: HT_ROUNDS rounds, each round runs the three arms one after another in a rotated order
# Environment from the Worker: HUMEM_HOST_CPU (cores' worth of the claim), HUMEMOPS_RUN_SAMPLES (timed claims; its `throttle_ms` is the heat check).
# Heat rule: a round counts when its throttled time is at most HEAT_MAX_PCT percent (1) of its wall time. `throttle_ms` is a running total that starts again at 0 when the Worker restarts: then the growth is the new total.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
OUT="${OUT:?OUT names the claim}"
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: rebuild the folder, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
[ -d "$HT_DATA/wiki-cohere-768" ] || HT_DATA=/bulk/$USER/mmdb-data/vectors
CPU="${HUMEM_HOST_CPU:-$(nproc)}"; CPU="${CPU%.*}"; [ "$CPU" -ge 1 ] 2>/dev/null || CPU=$(nproc)
# build threads of the tier: 4 (the claim's 8 cores hold the writer, the searcher, the executor and 4 build threads); fewer when the claim is smaller
THREADS=4; [ "$CPU" -lt 6 ] && THREADS=$(( CPU > 2 ? CPU - 2 : 1 ))
mkdir -p "$OUT" "$HT_ROOT"
echo "COMMIT $(cat COMMIT) cpu=$CPU threads=$THREADS data=$HT_DATA root=$HT_ROOT"
BIN="$HT_ROOT/target/release/examples/churn645"
BASE="$HT_DATA/wiki-cohere-768/wikipedia_base_prefix1M.bin"; QRY="$HT_DATA/wiki-cohere-768/wikipedia_query.bin"
ARMS=(hf2 hf4 hf8)
analyze() { uv run --no-project python -I "$HERE/analyze_hardtail.py" "$1" > "$2"; }
# one arm of one round: $1 dir, $2 arm, $3 round, then n writes write-rate search-rate
cell() {
  local dir="$1" arm="$2" r="$3" n="$4" w="$5" wr="$6" sr="$7"
  "$BIN" run --data "$BASE" --queries "$QRY" --metric cosine --n "$n" --writes "$w" --write-rate "$wr" --search-rate "$sr" \
    --hard-tail-factor "${arm#hf}" --lag "$HT_LAG" --threads "$THREADS" --queries-n "$HT_QUERIES" --label "$arm" --round "$r" --out "$dir" 2>&1 | cut -c1-600
}
one_round() {
  local dir="$1" r="$2" n="$3" w="$4" wr="$5" sr="$6" shift=$(( ($2 - 1) % 3 )) order a
  order=("${ARMS[@]:shift}" "${ARMS[@]:0:shift}")
  mkdir -p "$dir"; echo "ORDER ${order[*]}" | tee "$dir/order.txt"
  for a in "${order[@]}"; do cell "$dir" "$a" "$r" "$n" "$w" "$wr" "$sr"; done
}
case "$OUT" in
  build)
    (cd src/rust && CARGO_TARGET_DIR="$HT_ROOT/target" cargo build --release --locked --example churn645) > "$OUT/cargo.log" 2>&1
    (cd src/rust && cargo --version) > "$OUT/versions.txt"; exit 0 ;;
  smoke)
    [ -x "$BIN" ] || { echo "run the claim build first" >&2; exit 2; }
    mkdir -p "$OUT/counting"
    for r in 1 2; do one_round "$OUT/counting" "$r" "$HT_SMOKE_N" "$HT_SMOKE_WRITES" "$HT_SMOKE_WRITE_RATE" "$HT_SMOKE_SEARCH_RATE"; done
    uv run --no-project python -I - "$OUT/counting" <<'PY'
import glob, json, sys
seen, seals = {}, 0
for p in glob.glob(sys.argv[1] + "/*.jsonl"):
    for l in open(p):
        d = json.loads(l)
        if d["kind"] == "result":
            seen[(d["label"], d["round"])] = (d["searches_scored"], d["recall_at_10"], d["adds"]); seals += d["seals"]
bad = {k: v for k, v in seen.items() if v[0] <= 0 or v[1] <= 0 or v[2] <= 0}
if len(seen) != 6 or bad or seals <= 0:
    sys.exit("smoke: %d of 6 cells, bad=%s, seals=%d" % (len(seen), bad, seals))
print("SMOKE ok: scored", {"%s/r%d" % k: v for k, v in sorted(seen.items())})
PY
    analyze "$OUT/counting" "$OUT/analysis.md"
    echo "SMOKE analysis rendered: $(wc -l < "$OUT/analysis.md") lines in $OUT/analysis.md"; exit 0 ;;
  ab) ;;
  *) echo "unknown claim OUT=$OUT" >&2; exit 2 ;;
esac
[ -n "${HUMEMOPS_RUN_SAMPLES:-}" ] || { echo "the Worker did not give HUMEMOPS_RUN_SAMPLES (a timed claim never starts without a heat check)" >&2; exit 2; }
[ -x "$BIN" ] || { echo "run the claim build first" >&2; exit 2; }
throttle() { tail -n 1 "$HUMEMOPS_RUN_SAMPLES" | grep -o '"throttle_ms": *[0-9]*' | grep -o '[0-9]*$' || echo 0; }
# exit 0 when the throttled share of a round is within the bound: $1 before, $2 after (ms), $3 wall seconds
heat_ok() { awk -v b="$1" -v a="$2" -v s="$3" -v m="$HEAT_MAX_PCT" 'BEGIN { g = (a >= b) ? a - b : a; exit !(s > 0 && 100 * g / (s * 1000) <= m) }'; }
cpustat() { awk '/^cpu /{b=$2+$3+$4+$7+$8+$9; t=b+$5+$6; print b, t}' /proc/stat; }
mkdir -p "$OUT/counting" "$OUT/rounds"
printf 'round\tattempt\tload1_start\tload1_end\thost_busy_pct\tpsi_cpu_some_avg10_end\tthrottle_before\tthrottle_after\twall_s\tcounts\n' > "$OUT/rounds.tsv"
bad=0
for R in $(seq 1 "$HT_ROUNDS"); do
  counted=""
  for ATT in 1 2 3; do
    D="$OUT/rounds/r$R-a$ATT"
    l0=$(cut -d' ' -f1 /proc/loadavg); read -r b0 t0 < <(cpustat); before="$(throttle)"; w0="$(date +%s.%N)"
    one_round "$D" "$R" "$HT_N" "$HT_WRITES" "$HT_WRITE_RATE" "$HT_SEARCH_RATE"
    after="$(throttle)"; wall="$(awk -v a="$w0" -v b="$(date +%s.%N)" 'BEGIN{printf "%.1f", b-a}')"; read -r b1 t1 < <(cpustat); l1=$(cut -d' ' -f1 /proc/loadavg)
    busy=$(awk -v b0="$b0" -v b1="$b1" -v t0="$t0" -v t1="$t1" 'BEGIN{ if (t1>t0) printf "%.1f", 100*(b1-b0)/(t1-t0); else print "n/a" }')
    psi=$(sed -n 's/^some .*avg10=\([0-9.]*\).*/\1/p' /proc/pressure/cpu 2>/dev/null | head -1)
    ok=no; heat_ok "$before" "$after" "$wall" && ok=yes
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$R" "$ATT" "$l0" "$l1" "$busy" "${psi:-n/a}" "$before" "$after" "$wall" "$ok" >> "$OUT/rounds.tsv"
    if [ "$ok" = yes ]; then counted="$ATT"; cp -- "$D"/*.jsonl "$OUT/counting/"; break; fi
  done
  [ -n "$counted" ] || { echo "round $R not decided because of heat (throttled share above $HEAT_MAX_PCT percent in all three attempts)" >> "$OUT/ATTEMPT-COUNTS"; bad=1; }
  [ -z "$counted" ] || echo "round $R counts attempt $counted" >> "$OUT/ATTEMPT-COUNTS"
done
analyze "$OUT/counting" "$OUT/analysis.md" || true
[ "$bad" = 0 ] || exit 3
