#!/usr/bin/env bash
# The update test of humemai/tiervec#723: DiskANN3 over SQLite, tiervec's SQLite adapter, SQLite vec1 and two exact scans, each as one claim. The Worker
# starts it as `bash ./run_ab.sh` with OUT=<claim>. All claims are untimed in the Tower's sense of "no timed A/B", but the stream is paced at 200
# operations per second and its latencies are read, so give a claim the cores it asks for (claims.tsv) and run no claim of this kit beside another
# timed job of the host. Claims (see README.txt):
#   build                              cargo build --release --locked of the program from src.tar
#   smoke                              every option on 3,000 rows, cosine and L2, 2,000 operations each: scored rows asserted for every option
#   tests                              rollback, savepoint, reopen and SIGKILL tests of DiskANN3 on SQLite (1,500 rows), cosine and L2
#   truth-<mix>-<size>-<metric>        the exact answers of the stream (shared by the claims of the same mix, size, metric)
#   tpl-<arm>-<size>-<metric>          the slow load of DiskANN3 (dk, dk2), saved once and copied by the claims that follow
#   <arm>-<mix>-<size>-<metric>        one run: arm dk dk2 tv tvt vec1 vec1a vec1b vec1x scan; mix read write; size 100k 1m; metric cos l2
#   sweep-exact-<metric>               the size at which an exact scan stops meeting the 100 ms search p99 limit
#   summary                            the tables of every claim folder in this kit (analyze.py)
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
OUT="${OUT:?OUT names the claim}"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: rebuild the folder, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH" TMPDIR="${TMPDIR:-$HOME/build-scratch/tmp}" DK_ALPHA DK_CACHE_MIB DK_MMAP_MIB VEC1_SEED
# one target folder per pin: every file of src.tar has the same date (make_kit.sh), so cargo would take a target folder of other sources for up to date
TARGET="$KIT_WORK/target-$KIT_PIN"
BIN="$TARGET/release/diskann3-sqlite-proto"
mkdir -p "$OUT" "$KIT_WORK/shared"
CPUS="${HUMEM_HOST_CPU:-$(nproc)}"; CPUS="${CPUS%%.*}"
{ echo "claim=$OUT pin=$KIT_PIN"; echo "host_cpu=${HUMEM_HOST_CPU:-} host_memory_gb=${HUMEM_HOST_MEMORY_GB:-} nproc=$(nproc)"; date -u +%FT%TZ; uname -r
  grep -m1 'model name' /proc/cpuinfo || true; cat /proc/loadavg; } > "$OUT/env.txt"

# Core type: a timed claim runs on the performance (P) cores only, on every host, and the kit finds them itself (the Worker's core set, if it
# gives one, is intersected with them). A host with one core type (no /sys/devices/cpu_core) runs on the cores it was given. The set is recorded.
expand_list() { # "0-3,8" -> one number per line
  local part
  for part in ${1//,/ }; do
    if [[ "$part" == *-* ]]; then seq "${part%-*}" "${part#*-}"; else echo "$part"; fi
  done
}
case "$OUT" in
  *-100k-*) DK_CACHE_MIB=$KIT_CACHE_MIB_100K ;;
  *-1m-*) DK_CACHE_MIB=$KIT_CACHE_MIB_1M ;;
  sweep-exact-*) DK_CACHE_MIB=$KIT_CACHE_MIB_SWEEP ;;
  *) DK_CACHE_MIB=$KIT_CACHE_MIB_SMALL ;;
esac
TS=(); CORE_TYPE=uniform; CPU_SET=$(awk '/^Cpus_allowed_list:/{print $2}' /proc/self/status)
if [[ "$OUT" =~ ^(smoke|sweep-exact-.*|(dk|dk2|tv|tvt|vec1|vec1a|vec1b|vec1x|scan)-(read|write)-.*)$ ]]; then
  if [ -r /sys/devices/cpu_core/cpus ]; then
    CORE_TYPE=P
    CPU_SET=$(comm -12 <(expand_list "$CPU_SET" | sort) <(expand_list "$(cat /sys/devices/cpu_core/cpus)" | sort) | paste -sd, -)
    NEED_CPUS=${HUMEM_HOST_CPU:-2}; NEED_CPUS=${NEED_CPUS%%.*}
    if [ "$(echo "$CPU_SET" | tr ',' '\n' | grep -c .)" -lt "$NEED_CPUS" ]; then
      printf 'refused: fewer performance cores than the cpu of the claim (%s) in the allowed set (P cores %s, allowed %s)\n' "$NEED_CPUS" "$(cat /sys/devices/cpu_core/cpus)" "$(awk '/^Cpus_allowed_list:/{print $2}' /proc/self/status)" | tee "$OUT/REFUSED.txt" >&2
      exit 4
    fi
  fi
  TS=(taskset -c "$CPU_SET")
fi
{ echo "core_type=$CORE_TYPE cpu_set=$CPU_SET"; echo "DK_CACHE_MIB=$DK_CACHE_MIB DK_MMAP_MIB=$DK_MMAP_MIB VEC1_SEED=$VEC1_SEED"; } >> "$OUT/env.txt"

ensure_bin() { # several claims may start at once: one builds under the lock, the others wait and find the binary
  (
    flock -x 9
    if [ ! -x "$BIN" ] || [ "$(cat "$KIT_WORK/pin.txt" 2>/dev/null)" != "$KIT_PIN" ]; then
      rm -rf "$KIT_WORK/src"; mkdir -p "$KIT_WORK/src"
      tar -xf "$HERE/src.tar" -C "$KIT_WORK/src"
      ( cd "$KIT_WORK/src/research/723-reuse/diskann3" && CARGO_TARGET_DIR="$TARGET" CARGO_BUILD_JOBS=$(( CPUS < 3 ? CPUS : 3 )) nice -n 10 cargo build --release --locked ) > "$HERE/$OUT/cargo.log" 2>&1
      test -x "$BIN"
      echo "$KIT_PIN" > "$KIT_WORK/pin.txt"
    fi
  ) 9> "$KIT_WORK/build.lock"
}
size_n() { case "$1" in 100k) echo 100000;; 1m) echo 1000000;; *) echo "unknown size $1" >&2; return 2;; esac; }
pool_of() { case "$1" in 100k) echo "$KIT_POOL_100K";; 1m) echo "$KIT_POOL_1M";; esac; }
ops_of() { local v="KIT_OPS_${1^^}_${2^^}"; echo "${!v}"; }
fix_of() { # arm size -> "--fix P" for vec1a and vec1b
  local v
  case "$1" in vec1a) v="KIT_VEC1A_${2^^}"; echo "--fix ${!v}";; vec1b) v="KIT_VEC1B_${2^^}"; echo "--fix ${!v}";; *) echo "";; esac
}
arm_of() { case "$1" in vec1a|vec1b) echo vec1;; *) echo "$1";; esac; }
shared_of() { echo "$KIT_WORK/shared/$2-$1"; } # size metric
run_stream() { # arm-name size mix metric ops rate truth work-folder extra...
  local a="$1" size="$2" mix="$3" metric="$4" ops="$5" rate="$6" truth="$7" w="$8"; shift 8
  local n; n=$(size_n "$size")
  # shellcheck disable=SC2046
  "${TS[@]}" "$BIN" stream --metric "$metric" --arm "$(arm_of "$a")" $(fix_of "$a" "$size") --n "$n" --ops "$ops" --mix "$mix" --rate "$rate" --pool "$(pool_of "$size")" \
    --queries "$KIT_QUERIES" --truth "$truth" --work "$w" --out "$HERE/$OUT/result.jsonl" "$@" 2>&1 | tee -a "$HERE/$OUT/console.txt"
  [ "${PIPESTATUS[0]}" -eq 0 ] || { echo "the program failed" >&2; exit 3; }
}

case "$OUT" in
  build) ensure_bin; echo "pin $KIT_PIN" > "$OUT/pin.txt"; exit 0 ;;
  summary)
    uv run --no-project python -I "$HERE/analyze.py" "$HERE"/*/result.jsonl > "$OUT/tables.md"; cat "$OUT/tables.md"; exit 0 ;;
esac
ensure_bin
W="$KIT_WORK/claims/$OUT"; rm -rf "$W"; mkdir -p "$W"
trap 'rm -rf "$W"' EXIT

case "$OUT" in
  smoke)
    : > "$OUT/result.jsonl"
    D="$KIT_POOL_100K"
    "$BIN" metriccheck --pool "$D" --queries "$KIT_QUERIES" --n 3000 | tee "$OUT/metriccheck.txt"
    for metric in cos l2; do
      "$BIN" gen --metric "$metric" --pool "$D" --queries "$KIT_QUERIES" --n 3000 --ops 2000 --mix write --seed 1 --out "$W/truth-$metric.bin"
      for a in dk dk2 tv tvt vec1 vec1a vec1b vec1x scan; do
        # shellcheck disable=SC2046
        "${TS[@]}" "$BIN" stream --metric "$metric" --arm "$(arm_of "$a")" $(case $a in vec1a) echo --fix 32;; vec1b) echo --fix 64;; esac) --n 3000 --ops 2000 --mix write --rate 0 --pool "$D" \
          --queries "$KIT_QUERIES" --truth "$W/truth-$metric.bin" --work "$W" --out "$OUT/result.jsonl" 2>&1 | tee -a "$OUT/console.txt"
        [ "${PIPESTATUS[0]}" -eq 0 ] || { echo "the program failed: $a $metric" >&2; exit 3; }
      done
    done
    uv run --no-project python -I "$HERE/check_smoke.py" "$OUT/result.jsonl" "$OUT/metriccheck.txt" | tee "$OUT/check.txt"
    uv run --no-project python -I "$HERE/analyze.py" "$OUT/result.jsonl" > "$OUT/tables.md"
    ;;
  tests)
    for metric in cos l2; do
      "$BIN" test --metric "$metric" --pool "$KIT_POOL_100K" --work "$W" --n 1500 --kills 12 2>&1 | tee -a "$OUT/console.txt"
      [ "${PIPESTATUS[0]}" -eq 0 ] || { echo "a test failed ($metric)" >&2; exit 3; }
    done
    ;;
  sweep-exact-*)
    metric="${OUT##*-}"
    : > "$OUT/result.jsonl"
    for n in 10000 25000 50000 100000 200000 400000 800000; do
      "$BIN" gen --metric "$metric" --pool "$KIT_POOL_1M" --queries "$KIT_QUERIES" --n "$n" --ops 10 --mix write --seed 1 --out "$W/truth-$n.bin"
      for arm in scan vec1x; do
        "${TS[@]}" "$BIN" stream --metric "$metric" --arm "$arm" --n "$n" --ops 10 --mix write --rate 0 --no-ckpt 1 --pool "$KIT_POOL_1M" --queries "$KIT_QUERIES" \
          --truth "$W/truth-$n.bin" --work "$W" --out "$OUT/result.jsonl" 2>&1 | tee -a "$OUT/console.txt"
        [ "${PIPESTATUS[0]}" -eq 0 ] || exit 3
        rm -f "$W"/*.db "$W"/*.db-wal "$W"/*.db-shm
      done
    done
    ;;
  truth-*)
    [[ "$OUT" =~ ^truth-(read|write)-(100k|1m)-(cos|l2)$ ]] || { echo "unknown claim $OUT" >&2; exit 2; }
    mix="${BASH_REMATCH[1]}"; size="${BASH_REMATCH[2]}"; metric="${BASH_REMATCH[3]}"
    n=$(size_n "$size"); ops=$(ops_of "$mix" "$size"); s=$(shared_of "$size" "$metric"); mkdir -p "$s"
    "$BIN" gen --metric "$metric" --pool "$(pool_of "$size")" --queries "$KIT_QUERIES" --n "$n" --ops "$ops" --mix "$mix" --seed 1 --out "$s/truth-$mix-$n-$ops.bin" 2>&1 | tee -a "$OUT/console.txt"
    [ "${PIPESTATUS[0]}" -eq 0 ] && [ -s "$s/truth-$mix-$n-$ops.bin" ]
    ;;
  tpl-*)
    [[ "$OUT" =~ ^tpl-(dk|dk2)-(100k|1m)-(cos|l2)$ ]] || { echo "unknown claim $OUT" >&2; exit 2; }
    arm="${BASH_REMATCH[1]}"; size="${BASH_REMATCH[2]}"; metric="${BASH_REMATCH[3]}"
    n=$(size_n "$size"); s=$(shared_of "$size" "$metric"); mkdir -p "$s/tpl"
    "${TS[@]}" "$BIN" stream --metric "$metric" --arm "$arm" --n "$n" --ops 10 --mix write --rate 0 --build-only 1 --pool "$(pool_of "$size")" --queries "$KIT_QUERIES" \
      --work "$W" --template "$s/tpl" --out "$HERE/$OUT/result.jsonl.build" 2>&1 | tee -a "$OUT/console.txt"
    [ "${PIPESTATUS[0]}" -eq 0 ] && [ -s "$s/tpl/$arm-$n.base.db" ]
    ;;
  *)
    [[ "$OUT" =~ ^(dk|dk2|tv|tvt|vec1|vec1a|vec1b|vec1x|scan)-(read|write)-(100k|1m)-(cos|l2)$ ]] || { echo "unknown claim $OUT" >&2; exit 2; }
    arm="${BASH_REMATCH[1]}"; mix="${BASH_REMATCH[2]}"; size="${BASH_REMATCH[3]}"; metric="${BASH_REMATCH[4]}"
    n=$(size_n "$size"); ops=$(ops_of "$mix" "$size"); s=$(shared_of "$size" "$metric")
    truth="$s/truth-$mix-$n-$ops.bin"
    [ -s "$truth" ] || { echo "the claim truth-$mix-$size-$metric has not run: $truth is missing" >&2; exit 3; }
    tpl=(); case "$arm" in dk|dk2) [ -s "$s/tpl/$arm-$n.base.db" ] || { echo "the claim tpl-$arm-$size-$metric has not run" >&2; exit 3; }; tpl=(--template "$s/tpl");; esac
    run_stream "$arm" "$size" "$mix" "$metric" "$ops" "$KIT_RATE" "$truth" "$W" "${tpl[@]}"
    [ -s "$OUT/result.jsonl" ] || { echo "no result line" >&2; exit 3; }
    ;;
esac
