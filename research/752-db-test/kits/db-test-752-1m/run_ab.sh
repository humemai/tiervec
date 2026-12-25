#!/usr/bin/env bash
# The database test (README.txt; config.env has the size). Start it as `bash ./run_ab.sh` with OUT=<label>.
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
# the exact answers and the pools: a folder of their own for every set of inputs (and `run` checks the key beside the answers again). DATA_SHA
# (config.env): the commit that made them, when SHA moved on and nothing that makes data changed
inputs="${DATA_SHA:-$SHA} $MIXES $REUSE_AFTER $N $WRITE_OPS $AGING_OPS $SETTLE $SEED $FIRST_ROW $QUERY_RANGES $POOL_SOURCE $(stat -c %s "$POOL_SOURCE") $QUERY_SOURCE $(stat -c %s "$QUERY_SOURCE")"
DATA="$WORK/data-$(printf '%s' "$inputs" | sha256sum | cut -c1-16)"
# made elsewhere and only read: the smoke still makes its own small files under WORK
SMOKE_DATA="$DATA/smoke"
if [ -n "${DATA_IN:-}" ]; then
    DATA="$DATA_IN"
    SMOKE_DATA="$WORK/smoke-$SHA"
fi
DONE="$DATA/done"
[ -z "${DATA_IN:-}" ] || DONE="$WORK/data-checked-$SHA"
BIN="$CARGO_TARGET_DIR/release/dbtest"
say() { echo "$*" | tee -a "$R/console.txt"; }
need() { [ -f "$1" ] || { say "missing $1: run the label $2 first"; exit 4; }; }
# milliseconds that the processor package was held back by heat since boot
THROTTLE="${KIT_THROTTLE_FILE:-/sys/devices/system/cpu/cpu0/thermal_throttle/package_throttle_total_time_ms}"
need_throttle() { [ -r "$THROTTLE" ] || { say "MISSING $THROTTLE: heat throttling cannot be read on this host, so nothing here can be counted"; exit 4; }; }

# engines.tsv holds the library test's picks: a difference stops the label
picks() {
    local rc=0
    uv run --no-project python -I "$SRC/picks.py" check "$ENGINES_FILE" 2>&1 | tee -a "$R/console.txt" || rc=$?
    [ "$rc" != 4 ] || say "engines.tsv is not the library test's picks"
    [ "$rc" = 0 ] || { say "picks.py check: exit $rc"; exit 4; }
}

common() { # mix
    if [ "$1" = write ]; then
        ARGS_MIX=(--pool "$DATA/write-pool.bin" --queries "$DATA/queries.bin" --truth-dir "$DATA/write" --n "$N" --ops "$WRITE_OPS" --seed "$SEED" --mix write)
    else
        ARGS_MIX=(--pool "$DATA/aging-pool.bin" --queries "$DATA/queries.bin" --truth-dir "$DATA/aging" --n "$N" --ops "$AGING_OPS" --settle-ops "$SETTLE" --seed "$SEED" --mix aging)
        [ "$REUSE_AFTER" = 0 ] || ARGS_MIX+=(--reuse-after "$REUSE_AFTER")
    fi
}
# the two pools (rows from FIRST_ROW of the source), the queries in the order the harness reads them, and the exact answers of both mixes
generate() {
    local mix
    mkdir -p "$DATA"
    "$BIN" slice --in "$QUERY_SOURCE" --ranges "$QUERY_RANGES" --out "$DATA/queries.bin"
    for mix in $MIXES; do
        mkdir -p "$DATA/$mix"
        if [ "$mix" = write ]; then
            "$BIN" slice --in "$POOL_SOURCE" --ranges "$FIRST_ROW:$((N + WRITE_OPS))" --out "$DATA/write-pool.bin"
        else
            "$BIN" aging-pool --pool "$POOL_SOURCE" --first-row "$FIRST_ROW" --out "$DATA/aging-pool.bin" --n "$N" --ops "$AGING_OPS" --settle-ops "$SETTLE" --seed "$SEED" --reuse-after "$REUSE_AFTER"
        fi
        common "$mix"
        "$BIN" gen "${ARGS_MIX[@]}"
    done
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
order)
    # the counted labels in the order to run them, a line for what runs side by side. r4 and r5 only for a cell whose first three spread
    # more than 5%
    # every round and mix is shuffled on its own (a fixed seed), so that an engine seldom has the same neighbours in every round
    mapfile -t list < <(uv run --no-project python -c '
import random, sys
engines, mixes, core = sys.argv[1].split(), sys.argv[2].split(), sys.argv[3]
for r in (1, 2, 3):
    for mix in mixes:
        for e in random.Random(f"{r}-{mix}").sample(engines, len(engines)):
            print(f"{e}-{mix}-{core}-r{r}")
' "$RUN_ENGINES" "$MIXES" "${CORE:-p}")
    [ "${#list[@]}" != 0 ] || { say "no order: see the message above, or RUN_ENGINES is empty"; exit 3; }
    {
        echo "# $PLACE: at most $LANES runs at once, each line after the one before it has finished"
        for ((i = 0; i < ${#list[@]}; i += LANES)); do echo "${list[@]:i:LANES}"; done
    } | tee "$R/order-${CORE:-p}.txt"
    ;;
build)
    jobs="${HUMEM_HOST_CPU:-2}" jobs="${jobs%.*}" # one compiler for each core of the claim; one for each core of the host needs more memory than the claim
    export CARGO_BUILD_JOBS="$jobs" CMAKE_BUILD_PARALLEL_LEVEL="$jobs" JOBS="$jobs"
    [ -d "$WORK/src-$SHA/.git" ] || git clone -q "$REPO" "$WORK/src-$SHA"
    git -C "$WORK/src-$SHA" checkout -q "$SHA"
    FAISS_ROOT="$WORK/faiss" bash "$SRC/kit.sh" build >> "$R/console.txt" 2>&1
    picks
    ;;
data)
    need "$BIN" build
    if [ -n "${DATA_IN:-}" ]; then
        # nothing is made: the files are read where they are, and their sums must be what their maker wrote
        { (cd "$DATA" && sha256sum --strict -c pool.sha256) && (cd "$DATA/aging" && sha256sum --strict -c truth.sha256); } >> "$R/console.txt" 2>&1 ||
            { say "the files under $DATA_IN are missing or changed"; exit 4; }
        touch "$WORK/data-checked-$SHA"
    else
        generate >> "$R/console.txt" 2>&1
        touch "$DATA/done"
    fi
    ;;
keep)
    # the rows that the timed runs read from the pools stay in memory for KEEP_HOURS or until this job is stopped (EX63's kernel throws file pages
    # out although memory is free). Untimed; it runs beside the timed runs
    need "$DONE" data
    spans=()
    for mix in $MIXES; do spans+=("$DATA/$mix-pool.bin:0:all"); done
    uv run --no-project python -I "$HERE/warm.py" keep "$KEEP_HOURS" "${spans[@]}" 2>&1 | tee -a "$R/console.txt"
    ;;
smoke)
    need "$DONE" data
    need_throttle
    picks
    # small streams on rows of the first 1,000,000, every engine, the sampler outside the program comparing its figures
    N=5000 WRITE_OPS=4000 AGING_OPS=20000 SETTLE=3000 FIRST_ROW=0 DATA="$SMOKE_DATA"
    [ "$REUSE_AFTER" = 0 ] || REUSE_AFTER=1000
    generate >> "$R/console.txt" 2>&1
    failed=0
    # shellcheck source=../../engines.sh
    . "$SRC/engines.sh"
    for e in $ENGINES_ALL; do
        for mix in $MIXES; do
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
    : > "$R/summary.md"
    for mix in $MIXES; do
        for c in p e; do
            # counted runs only: a label without RAN has not passed every check
            files=()
            for d in "$HERE"/results/*-"$mix"-"$c"-r*/; do
                [ ! -f "$d/RAN" ] || files+=("${d}result.jsonl")
            done
            [ "${#files[@]}" != 0 ] || continue
            { echo "## $mix, $c cores" && uv run --no-project python "$SRC/summary.py" "${files[@]}" 2>&1; } | tee -a "$R/summary.md"
        done
    done
    for d in "$HERE"/results/*/; do
        [ ! -f "$d/RAN" ] || continue
        f=("$d"FAILED-*)
        [ ! -f "${f[0]}" ] || echo "failed and never counted: $(basename "$d") (${#f[@]} attempts)" | tee -a "$R/summary.md"
        t=("$d"result.throttled-*)
        [ ! -f "${t[0]}" ] || echo "throttled by heat and never counted: $(basename "$d") (${#t[@]} attempts)" | tee -a "$R/summary.md"
        # stopped or killed before the kit could say why
        [ -f "${f[0]}" ] || [ -f "${t[0]}" ] || [ ! -f "$d/HOST" ] || echo "not finished, not counted: $(basename "$d")" | tee -a "$R/summary.md"
    done
    ;;
*)
    [[ "$OUT" =~ ^([a-z0-9-]+)-(write|aging)-([pe])-r([1-5])$ ]] || { say "bad label $OUT"; exit 2; }
    engine="${BASH_REMATCH[1]}" mix="${BASH_REMATCH[2]}"
    [[ " $MIXES " == *" $mix "* ]] || { say "this kit has no $mix mix"; exit 2; }
    [ ! -f "$R/RAN" ] || { say "$OUT has a counted run already"; exit 2; }
    need "$DONE" data
    need_throttle
    picks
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
    rm -f "$R/result.jsonl" "$R/throttle.txt" "$R/throttle.tsv" "$R/limits.txt"
    hostname > "$R/HOST"
    { nproc && grep Cpus_allowed_list /proc/self/status && uname -r; } > "$R/env.txt"
    # the job's limits, which every counted run of a table must share
    cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
    echo "cpus=$(nproc) cpu.max=$(cat "$cg/cpu.max" 2> /dev/null | tr ' ' '/') memory.max=$(cat "$cg/memory.max" 2> /dev/null)" > "$R/limits.txt"
    kills=$KILLS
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
    load_start=$(cut -d' ' -f1 /proc/loadavg)
    rc=0
    one "$engine" "$mix" "$R/result.jsonl" --kills "$kills" || rc=$?
    end=$(date +%s.%N)
    read -r after < "$THROTTLE"
    kill "$sampler" 2> /dev/null || true
    measured=$(awk -v a="$start" -v b="$end" 'BEGIN { printf "%.1f", b - a }')
    echo "package_throttle_ms=$((after - before)) measured_s=$measured load_start=$load_start load_end=$(cut -d' ' -f1 /proc/loadavg)" > "$R/throttle.txt"
    [ "$rc" = 0 ] || { echo "exit $rc" > "$R/FAILED-${end%.*}"; say "the program failed"; exit 3; }
    if awk -v ms="$((after - before))" -v s="$measured" 'BEGIN { exit !(ms / 1000 > 0.01 * s) }'; then
        mv "$R/result.jsonl" "$R/result.throttled-${end%.*}.jsonl"
        say "NOT COUNTED: the package was throttled by heat for $((after - before)) ms of $measured s; run this label again"
        exit 5
    fi
    echo "$SHA" > "$R/RAN"
    ;;
esac
