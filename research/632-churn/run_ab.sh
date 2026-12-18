#!/usr/bin/env bash
# Timed churn study of tiervec's SQLite adapter against the SQLite vector indexes (humemai/tiervec#632, #640), one claim per run. The Worker starts it as
# `bash ./run_ab.sh` with OUT=<claim>:
#   build                          untimed: cargo build --release --locked of src/bench/vec1 (the Rust harness and runbook writer), vec1.so for the Python arms, the Python pins
#   smoke                          untimed: a pool of 40,000 real vectors, a 2,000-row runbook, and every arm on it (window 1,500 operations); every arm must print scored rows
#   pool-wiki-100k, pool-wiki-1m   untimed: the pool of real vectors (Wikipedia Cohere 768, 8 clusters) that the runbooks of that size are drawn from
#   data-<data>-<size>-<mix>       untimed: the runbook of one data set, size and mix (data wiki or gen, size 100k or 1m, mix read or write; gen exists at 100k only), and its SHA-256
#   <data>-<size>-<mix>-r<N>       timed: run N (1 to 5) of every arm on one runbook, the arms interleaved in an order rotated by N (CHURN_ARMS of config.env, A/A control included)
#   summary                        untimed: tables from the result files of the claims in this folder (summarize.py)
# Environment from the Worker: HUMEM_HOST_CPU (cores' worth of the claim), HUMEM_HOST_MEMORY_GB, HUMEMOPS_RUN_SAMPLES (timed claims; its `throttle_ms` is the heat check).
# The kit pins nothing: it uses the cores it is given (nproc follows the affinity of the process; on a hybrid CPU the Worker puts the claim on performance cores through `cpus`).
# Heat rule (PREREG.md): an arm's run whose host throttled for more than 1 percent of its time (throttle_ms of HUMEMOPS_RUN_SAMPLES grew by more than 1 percent of the run's
# milliseconds) is invalid and runs again, at most twice; three throttled attempts of an arm mean "not decided because of heat" (exit 3). If the counter went down during the
# run (the job runner restarted), the new total counts as its throttling and heat.tsv says `restarted`. A timed claim without HUMEMOPS_RUN_SAMPLES stops at once (exit 2).
# Every attempt keeps its folder $OUT/<arm>/attempt-N; the counting one is copied to $OUT/<arm>/result.txt.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
OUT="${OUT:?OUT names the claim}"
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: rebuild the folder, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
[ -d "$CHURN_DATA/wiki-cohere-768" ] || CHURN_DATA=/bulk/$USER/mmdb-data/vectors
CPU="${HUMEM_HOST_CPU:-$(nproc)}"; CPU="${CPU%.*}"; [ "$CPU" -ge 1 ] 2>/dev/null || CPU=$(nproc)
# build, training and scoring threads of every arm: the claim's cores minus one (the operation thread), at most 6, at least 1; the same for every arm
CHURN_THREADS=$(( CPU - 1 )); [ "$CHURN_THREADS" -gt 6 ] && CHURN_THREADS=6; [ "$CHURN_THREADS" -lt 1 ] && CHURN_THREADS=1
mkdir -p "$OUT" "$CHURN_WORK"
echo "COMMIT $(cat COMMIT) (the commit of humemai/tiervec that src/ is a git archive of); cpu=$CPU memory_gb=${HUMEM_HOST_MEMORY_GB:-unset} threads=$CHURN_THREADS affinity=$(nproc) data=$CHURN_DATA work=$CHURN_WORK"
# the build takes the lock alone; every other claim shares it (several may run at once, none while the build runs)
exec 9>"$CHURN_WORK/build.lock"
case "$OUT" in build) flock 9 ;; *) flock -s 9 ;; esac
BIN="$CHURN_WORK/target/release/vec1-head-to-head"
PYRUN=(uv run --no-project --python "$CHURN_PY")
for p in $CHURN_PIP; do PYRUN+=(--with "$p"); done

case "$OUT" in
  build)
    flags=" $(grep -m1 '^flags' /proc/cpuinfo) "
    [[ "$flags" == *" avx2 "* && "$flags" == *" fma "* ]] || { echo "this host has no AVX2 and FMA (the vec1 object of the Python arm is built with them)" >&2; exit 2; }
    (cd src/bench/vec1 && CARGO_TARGET_DIR="$CHURN_WORK/target" cargo build --release --locked) > "$OUT/cargo.log" 2>&1
    # vec1 as shipped in SQLite 3.55.0 (src/bench/vec1/vec1/PIN names its SHA-256), as a loadable extension, the build line of its own header
    want="$(sed -n 's/^vec1_sha256=//p' src/bench/vec1/vec1/PIN)"
    [ "$(sha256sum src/bench/vec1/vec1/vec1.c | cut -d' ' -f1)" = "$want" ] || { echo "vec1.c differs from vec1/PIN" >&2; exit 2; }
    # sqlite3.h and sqlite3ext.h come from the SQLite that libsqlite3-sys bundles (bench/vec1/build.rs checks its version against vec1/PIN), not from the host: a host without the
    # development package of SQLite has none
    inc="$(cd src/bench/vec1 && cargo metadata --format-version 1 --locked --filter-platform x86_64-unknown-linux-gnu 2>> "$HERE/$OUT/cargo.log" \
      | uv run --no-project python -I -c 'import json, os, sys
print(*[os.path.dirname(p["manifest_path"]) for p in json.load(sys.stdin)["packages"] if p["name"] == "libsqlite3-sys"])')/sqlite3"
    [ -s "$inc/sqlite3.h" ] && [ -s "$inc/sqlite3ext.h" ] || { echo "no SQLite headers in $inc" >&2; exit 2; }
    gcc -O3 -DNDEBUG -mavx2 -mfma -I "$inc" src/bench/vec1/vec1/vec1.c -shared -fPIC -o "$CHURN_WORK/vec1.so" -lm
    "${PYRUN[@]}" python -I -c 'import numpy, apsw, sqlite_vec, libsql; print("python deps ok", numpy.__version__, "apsw", apsw.apsw_version(), "sqlite", apsw.sqlite_lib_version())' > "$OUT/versions.txt"
    { (cd src/bench/vec1 && cargo --version); gcc --version | head -1; "$BIN" 2>&1 | head -1 || true; } >> "$OUT/versions.txt"
    exit 0 ;;
esac
[ -x "$BIN" ] && [ -s "$CHURN_WORK/vec1.so" ] || { echo "run the claim build first" >&2; exit 2; }

# the pool of real vectors: $1 name, $2 source file of the data set under CHURN_DATA, $3 rows of the pool (meta.properties is written last: it says the pool is whole)
make_pool() {
  [ -s "$CHURN_WORK/pool-$1/meta.properties" ] || { rm -rf "$CHURN_WORK/pool-$1"; "${PYRUN[@]}" python -I ./prep_pool_bin.py "$CHURN_DATA/$2" "$CHURN_WORK/pool-$1" --rows "$3" | tee -a "$OUT/data.log"; }
}
# a runbook: $1 file name, $2 rows, $3 mix, then the options of the writer (--pool DIR for real vectors, or --latent N for generated ones); the SHA-256 goes beside it
make_runbook() {
  local f="$1" rows="$2" mix="$3" turn="$4"; shift 4
  if [ ! -s "$CHURN_WORK/$f.sha256" ]; then
    rm -f "$CHURN_WORK/$f"
    "$BIN" write-runbook --out "$CHURN_WORK/$f.part" --rows "$rows" --dim "$CHURN_DIM" --mix "$mix" --seed "$CHURN_SEED" --turnover "$turn" --min-window-ops "${MIN_WINDOW:-$CHURN_WINDOW_OPS}" "$@" | tee -a "$OUT/data.log"
    mv "$CHURN_WORK/$f.part" "$CHURN_WORK/$f"
    (cd "$CHURN_WORK" && sha256sum "$f") > "$CHURN_WORK/$f.sha256.part" && mv "$CHURN_WORK/$f.sha256.part" "$CHURN_WORK/$f.sha256"
  fi
  cp "$CHURN_WORK/$f.sha256" "$OUT/"; cat "$CHURN_WORK/$f.sha256"
}

# one arm on one runbook, into the folder $1 (the work folder of the run is $CHURN_WORK/cell-<claim>-<arm>)
run_arm() { # <arm> <runbook file> <runbook sha256> <rate> <window-ops> <score-queries> <folder>
  local arm="$1" rb="$2" sha="$3" rate="$4" window="$5" score="$6" dir="$7" work
  work="$CHURN_WORK/cell-$(echo "$dir" | tr '/' '_')"
  local st=0
  rm -rf "$work"; mkdir -p "$work" "$dir"
  case "$arm" in
    tv-sqlite|tv-sqlite-aa)
      "$BIN" churn --arm "$arm" --runbook "$CHURN_WORK/$rb" --runbook-sha256 "$sha" --work "$work" --out "$dir" --rate "$rate" --window-ops "$window" \
        --score-queries "$score" --warmup "$CHURN_WARMUP" --threads "$CHURN_THREADS" --host-label "${CHURN_HOST:-$(hostname -s)}" 2>&1 | tee "$dir/run.log" | cut -c1-400 || st=$? ;;
    sqlite-vec|vec1|libsql)
      "${PYRUN[@]}" python -I ./churn_sqlite.py --arm "$arm" --runbook "$CHURN_WORK/$rb" --runbook-sha256 "$sha" --work "$work" --out "$dir" --rate "$rate" --window-ops "$window" \
        --score-queries "$score" --warmup "$CHURN_WARMUP" --nprobe "$CHURN_VEC1_NPROBE" --threads "$CHURN_THREADS" --vec1-so "$CHURN_WORK/vec1.so" \
        --host-label "${CHURN_HOST:-$(hostname -s)}" 2>&1 | tee "$dir/run.log" | cut -c1-400 || st=$? ;;
    *) echo "unknown arm $arm" >&2; return 2 ;;
  esac
  rm -rf "$work"
  return "$st"
}

case "$OUT" in
  smoke)
    mkdir -p "$CHURN_WORK/smoke"
    [ -s "$CHURN_WORK/pool-smoke/meta.properties" ] || { rm -rf "$CHURN_WORK/pool-smoke"; "${PYRUN[@]}" python -I ./prep_pool_bin.py "$CHURN_DATA/wiki-cohere-768/wikipedia_base_prefix1M.bin" "$CHURN_WORK/pool-smoke" --rows 40000 | tee "$OUT/data.log"; }
    rm -f "$CHURN_WORK/rb-smoke.rb.sha256"
    MIN_WINDOW=1500 make_runbook rb-smoke.rb 2000 read "$CHURN_TURNOVER" --pool "$CHURN_WORK/pool-smoke"
    sha="$(cut -d' ' -f1 "$CHURN_WORK/rb-smoke.rb.sha256")"
    for arm in $CHURN_ARMS; do run_arm "$arm" rb-smoke.rb "$sha" 300 1500 50 "$OUT/$arm"; done
    # every arm printed a RUNG line with operations, scored queries and a recall above 0, and no failed write
    uv run --no-project python -I -c '
import re, sys
arms = sys.argv[2].split()
seen = {}
for a in arms:
    t = open("%s/%s/result.txt" % (sys.argv[1], a)).read()
    m = re.search(r"^RUNG .*? operations=(\d+) .*? refused=(\d+) .*? recallAt10=([0-9.]+) scoredQueries=(\d+)", t, re.M)
    seen[a] = None if not m else (int(m[1]), int(m[2]), float(m[3]), int(m[4]))
bad = [a for a, v in seen.items() if v is None or v[0] <= 0 or v[1] != 0 or v[2] <= 0 or v[3] <= 0]
print("SMOKE rows (operations, refused, recall, scored):", seen)
if bad:
    sys.exit("smoke: arms without scored rows: %s" % bad)
print("SMOKE ok: %d of %d arms scored" % (len(seen), len(arms)))' "$OUT" "$CHURN_ARMS"
    exit 0 ;;
  summary)
    uv run --no-project python -I ./summarize.py "$HERE" | tee "$OUT/summary.md"
    exit 0 ;;
  pool-wiki-100k) make_pool wiki-100k wiki-cohere-768/wikipedia_base_prefix1M.bin "$CHURN_POOL_ROWS_100K"; exit 0 ;;
  pool-wiki-1m) make_pool wiki-1m wiki-cohere-768/wikipedia_base_prefix10M.bin "$CHURN_POOL_ROWS_1M"; exit 0 ;;
esac

if [[ "$OUT" =~ ^data-(wiki-100k|wiki-1m|gen-100k)-(read|write)$ ]]; then
  SIZE="${BASH_REMATCH[1]}"; MIX="${BASH_REMATCH[2]}"
  case "$SIZE" in
    wiki-100k) ROWS=100000; SRC=(--pool "$CHURN_WORK/pool-wiki-100k") ;;
    wiki-1m)   ROWS=1000000; SRC=(--pool "$CHURN_WORK/pool-wiki-1m") ;;
    gen-100k)  ROWS=100000; SRC=(--latent "$CHURN_LATENT") ;;
  esac
  [ "$SIZE" = gen-100k ] || [ -s "${SRC[1]}/meta.properties" ] || { echo "run the claim pool-${SIZE} first" >&2; exit 2; }
  # one round retires a tenth of the rows; a round of the write mix at 100,000 rows has about 11,000 operations (writes are batched, 1 search per 8 rows), so that mix runs 5 rounds there;
  # the writer stops with an error (and no file) when fewer operations than the window follow the load
  TURN="$CHURN_TURNOVER"; [ "$MIX" = write ] && [ "$ROWS" = 100000 ] && TURN="$CHURN_TURNOVER_WRITE_100K"
  make_runbook "rb-$SIZE-$MIX.rb" "$ROWS" "$MIX" "$TURN" "${SRC[@]}"
  exit 0
fi

[[ "$OUT" =~ ^(wiki-100k|wiki-1m|gen-100k)-(read|write)-r([1-5])$ ]] || { echo "unknown claim OUT=$OUT" >&2; exit 2; }
SIZE="${BASH_REMATCH[1]}"; MIX="${BASH_REMATCH[2]}"; RUN="${BASH_REMATCH[3]}"
[ -n "${HUMEMOPS_RUN_SAMPLES:-}" ] || { echo "the Worker did not give HUMEMOPS_RUN_SAMPLES (a timed claim never starts without a heat check)" >&2; exit 2; }
RB="rb-$SIZE-$MIX.rb"
[ -s "$CHURN_WORK/$RB.sha256" ] || { echo "run the claim data-$SIZE-$MIX first" >&2; exit 2; }
# the runbook is the one that the data claim wrote: the same bytes for every arm (one check per claim; the arms are given the SHA-256)
(cd "$CHURN_WORK" && sha256sum --quiet -c "$RB.sha256") || { echo "the runbook $RB differs from its SHA-256" >&2; exit 2; }
SHA="$(cut -d' ' -f1 "$CHURN_WORK/$RB.sha256")"
cp "$CHURN_WORK/$RB.sha256" "$OUT/"
read -ra ALL <<< "$CHURN_ARMS"
shift=$(( (RUN - 1) % ${#ALL[@]} ))
ORDER=("${ALL[@]:shift}" "${ALL[@]:0:shift}")
echo "ORDER ${ORDER[*]}" | tee "$OUT/order.txt"
throttle() { tail -n 1 "$HUMEMOPS_RUN_SAMPLES" | grep -o '"throttle_ms": *[0-9]*' | grep -o '[0-9]*$' || echo 0; }
cpustat() { awk '/^cpu /{b=$2+$3+$4+$7+$8+$9; t=b+$5+$6; print b, t}' /proc/stat; }
printf 'arm\tattempt\trc\telapsed_ms\tthrottle_before\tthrottle_after\tthrottle_ms\tcounter\thost_busy_pct\tpsi_cpu_some_avg10\tcounts\n' > "$OUT/heat.tsv"
: > "$OUT/ATTEMPT-COUNTS"
undecided=0; broken=0
for ARM in "${ORDER[@]}"; do
  counted=""; rc=0
  rm -rf "$OUT/$ARM"  # an earlier invocation's attempts and result never stay beside this one's
  for ATT in 1 2 3; do
    A="$OUT/$ARM/attempt-$ATT"
    read -r b0 t0 < <(cpustat); before="$(throttle)"; s0=$(date +%s%N)
    rc=0; run_arm "$ARM" "$RB" "$SHA" "$CHURN_RATE" "$CHURN_WINDOW_OPS" "$CHURN_SCORE_QUERIES" "$A" || rc=$?
    s1=$(date +%s%N); after="$(throttle)"; read -r b1 t1 < <(cpustat)
    ms=$(( (s1 - s0) / 1000000 ))
    if [ "$after" -ge "$before" ]; then thr=$(( after - before )); ctr=normal; else thr="$after"; ctr=restarted; fi
    busy=$(awk -v b0="$b0" -v b1="$b1" -v t0="$t0" -v t1="$t1" 'BEGIN{ if (t1>t0) printf "%.1f", 100*(b1-b0)/(t1-t0); else print "n/a" }')
    psi=$(sed -n 's/^some .*avg10=\([0-9.]*\).*/\1/p' /proc/pressure/cpu 2>/dev/null | head -1)
    ok=no; [ $(( thr * 100 )) -le "$ms" ] && ok=yes
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$ARM" "$ATT" "$rc" "$ms" "$before" "$after" "$thr" "$ctr" "$busy" "${psi:-n/a}" "$ok" >> "$OUT/heat.tsv"
    if [ "$ok" = yes ]; then counted="$ATT"; break; fi
    echo "$ARM attempt $ATT is invalid: throttled $thr ms in $ms ms (rc=$rc is not a verdict)"
  done
  if [ -z "$counted" ]; then
    echo "$ARM: not decided because of heat (all 3 attempts throttled more than 1 percent)" >> "$OUT/ATTEMPT-COUNTS"; undecided=1; continue
  fi
  # rc 0 is a result, rc 1 is a failure inside the engine (a refused write: also a result); any other status is a fault of the harness
  if [ -s "$OUT/$ARM/attempt-$counted/result.txt" ] && { [ "$rc" = 0 ] || [ "$rc" = 1 ]; }; then
    cp "$OUT/$ARM/attempt-$counted/result.txt" "$OUT/$ARM/result.txt"
    echo "$ARM: counting attempt $counted (run rc=$rc)" >> "$OUT/ATTEMPT-COUNTS"
  else
    echo "$ARM: attempt $counted gave rc=$rc and no usable result: a harness fault, not a result" >> "$OUT/ATTEMPT-COUNTS"; broken=1
  fi
done
echo "claim $OUT finished (undecided=$undecided, harness faults=$broken)"
[ "$broken" = 0 ] || exit 2
[ "$undecided" = 0 ] || exit 3
exit 0
