#!/usr/bin/env bash
# The database test (README.txt; config.env has the size). The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
OUT="${OUT:?OUT names the label}"
set -a
# shellcheck source=config.env
. "$HERE/config.env"
set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
[[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "SHA is not set in config.env" >&2; exit 2; }
R="$HERE/results/$OUT"
mkdir -p "$R" "$WORK/tmp"
export TMPDIR="$WORK/tmp" CARGO_TARGET_DIR="$WORK/target-$SHA"
SRC="$WORK/src-$SHA/research/752-db-test"
export ENGINES_FILE="$HERE/engines.tsv"
# the exact answers and the pools: a folder of their own for every set of inputs (and `run` checks the key beside the answers again)
inputs="$SHA $N $WRITE_OPS $AGING_OPS $SETTLE $SEED $FIRST_ROW $QUERY_RANGES $POOL_SOURCE $(stat -c %s "$POOL_SOURCE") $QUERY_SOURCE $(stat -c %s "$QUERY_SOURCE")"
DATA="$WORK/data-$(printf '%s' "$inputs" | sha256sum | cut -c1-16)"
BIN="$CARGO_TARGET_DIR/release/dbtest"
say() { echo "$*" | tee -a "$R/console.txt"; }
need() { [ -f "$1" ] || { say "missing $1: run the label $2 first"; exit 4; }; }
# milliseconds that the processor package was held back by heat since boot
THROTTLE="${KIT_THROTTLE_FILE:-/sys/devices/system/cpu/cpu0/thermal_throttle/package_throttle_total_time_ms}"
need_throttle() { [ -r "$THROTTLE" ] || { say "MISSING $THROTTLE: heat throttling cannot be read on this host, so nothing here can be counted"; exit 4; }; }

common() { # mix
    if [ "$1" = write ]; then
        ARGS_MIX=(--pool "$DATA/write-pool.bin" --queries "$DATA/queries.bin" --truth-dir "$DATA/write" --n "$N" --ops "$WRITE_OPS" --seed "$SEED" --mix write)
    else
        ARGS_MIX=(--pool "$DATA/aging-pool.bin" --queries "$DATA/queries.bin" --truth-dir "$DATA/aging" --n "$N" --ops "$AGING_OPS" --settle-ops "$SETTLE" --seed "$SEED" --mix aging)
    fi
}
# the two pools (rows from FIRST_ROW of the source), the queries in the order the harness reads them, and the exact answers of both mixes
generate() {
    mkdir -p "$DATA/write" "$DATA/aging"
    "$BIN" slice --in "$POOL_SOURCE" --ranges "$FIRST_ROW:$((N + WRITE_OPS))" --out "$DATA/write-pool.bin"
    "$BIN" slice --in "$QUERY_SOURCE" --ranges "$QUERY_RANGES" --out "$DATA/queries.bin"
    common write
    "$BIN" gen "${ARGS_MIX[@]}"
    "$BIN" aging-pool --pool "$POOL_SOURCE" --first-row "$FIRST_ROW" --out "$DATA/aging-pool.bin" --n "$N" --ops "$AGING_OPS" --settle-ops "$SETTLE" --seed "$SEED"
    common aging
    "$BIN" gen "${ARGS_MIX[@]}"
}
one() { # engine mix out [extra arguments of dbtest run]
    local e="$1" mix="$2" out="$3" w="$WORK/run-$OUT"
    shift 3
    # shellcheck source=../../engines.sh
    adapters="$SRC/../752-core-bakeoff/adapters" && . "$SRC/engines.sh"
    engine_args "$e" || return 2
    common "$mix"
    local rc=0
    local run=("$BIN" run "${ARGS_MIX[@]}" --engine "$e" --dir "$w" --out "$out" "${ARGS[@]}" "$@")
    # the smoke compares the figures from outside, staying in the job's own control group ("-")
    [ "$OUT" != smoke ] || run=(uv run --no-project python "$SRC/crosscheck.py" "$out" - "${run[@]}")
    "${run[@]}" >> "$R/console.txt" 2>&1 || rc=$?
    rm -rf "$w"
    return "$rc"
}

case "$OUT" in
build)
    [ -d "$WORK/src-$SHA/.git" ] || git clone -q "$REPO" "$WORK/src-$SHA"
    git -C "$WORK/src-$SHA" checkout -q "$SHA"
    FAISS_ROOT="$WORK/faiss" bash "$SRC/kit.sh" build >> "$R/console.txt" 2>&1
    ;;
data)
    need "$BIN" build
    generate >> "$R/console.txt" 2>&1
    touch "$DATA/done"
    ;;
smoke)
    need "$DATA/done" data
    need_throttle
    # small streams on rows of the first 1,000,000, every engine, the sampler outside the program comparing its figures
    N=5000 WRITE_OPS=4000 AGING_OPS=20000 SETTLE=3000 FIRST_ROW=0 DATA="$DATA/smoke"
    generate >> "$R/console.txt" 2>&1
    failed=0
    # shellcheck source=../../engines.sh
    . "$SRC/engines.sh"
    for e in $ENGINES_ALL; do
        for mix in write aging; do
            kills=1
            [ "$e" != none ] || kills=0
            if one "$e" "$mix" "$R/$e-$mix.jsonl" --kills "$kills" && [ -s "$R/$e-$mix.jsonl" ]; then say "ok $e $mix"; else
                say "FAILED $e $mix"
                failed=3
            fi
        done
    done
    exit "$failed"
    ;;
summary)
    for mix in write aging; do
        for c in p e; do
            files=("$HERE"/results/*-"$mix"-"$c"-r*/result.jsonl)
            [ -f "${files[0]}" ] || continue
            { echo "## $mix, $c cores" && uv run --no-project python "$SRC/summary.py" "${files[@]}"; } | tee -a "$R/summary.md"
        done
    done
    ;;
*)
    [[ "$OUT" =~ ^([a-z0-9-]+)-(write|aging)-([pe])-r([1-5])$ ]] || { say "bad label $OUT"; exit 2; }
    engine="${BASH_REMATCH[1]}" mix="${BASH_REMATCH[2]}"
    [ ! -f "$R/RAN" ] || { say "$OUT has a counted run already"; exit 2; }
    need "$DATA/done" data
    need_throttle
    # the label's core type is the claim's: on a host with two types, every allowed CPU is of it
    kind=core
    [ "${BASH_REMATCH[3]}" = p ] || kind=atom
    if [ -f "/sys/devices/cpu_$kind/cpus" ]; then
        uv run --no-project python - "$(cat "/sys/devices/cpu_$kind/cpus")" "$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)" <<'PY' || { say "the job's CPUs are not of the type in the label"; exit 4; }
import sys

def cpus(spec):
    return {c for a, _, b in (p.partition("-") for p in spec.split(",")) for c in range(int(a), int(b or a) + 1)}

sys.exit(0 if cpus(sys.argv[2]) <= cpus(sys.argv[1]) else 1)
PY
    fi
    rm -f "$R/result.jsonl"
    hostname > "$R/HOST"
    { nproc && grep Cpus_allowed_list /proc/self/status && uname -r; } > "$R/env.txt"
    kills=3
    [ "$engine" != none ] || kills=0
    # the same rule for every engine: a run whose package was throttled by heat for more than 1% of its measured time is not counted
    (
        trap 'kill "${s:-}" 2> /dev/null; exit 0' TERM
        while :; do
            read -r ms < "$THROTTLE"
            printf '%(%s)T %s\n' -1 "$ms"
            sleep 5 &
            s=$!
            wait "$s"
        done
    ) > "$R/throttle.tsv" &
    sampler=$!
    trap 'kill "$sampler" 2> /dev/null || true' EXIT
    read -r before < "$THROTTLE"
    start=$(date +%s.%N)
    rc=0
    one "$engine" "$mix" "$R/result.jsonl" --kills "$kills" || rc=$?
    end=$(date +%s.%N)
    read -r after < "$THROTTLE"
    kill "$sampler" 2> /dev/null || true
    measured=$(awk -v a="$start" -v b="$end" 'BEGIN { printf "%.1f", b - a }')
    echo "package_throttle_ms=$((after - before)) measured_s=$measured" > "$R/throttle.txt"
    [ "$rc" = 0 ] || { say "the program failed"; exit 3; }
    if awk -v ms="$((after - before))" -v s="$measured" 'BEGIN { exit !(ms / 1000 > 0.01 * s) }'; then
        mv "$R/result.jsonl" "$R/result.throttled-${end%.*}.jsonl"
        say "NOT COUNTED: the package was throttled by heat for $((after - before)) ms of $measured s; run this label again"
        exit 5
    fi
    echo "$SHA" > "$R/RAN"
    ;;
esac
