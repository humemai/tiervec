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
# KIT_FILLER=1: a run that is only the partner of another one (a label that is counted already, run again beside a rerun); never counted
[ -z "${KIT_FILLER:-}" ] || R="$HERE/results/fillers/$OUT"
mkdir -p "$R" "$WORK/tmp"
export TMPDIR="$WORK/tmp" CARGO_TARGET_DIR="$WORK/target-$SHA"
SRC="$WORK/src-$SHA/research/752-db-test"
SRC2="$WORK/src-$SHA-tiervec-$SEGTWO_SHA"
export SEGTWO_TARGET_DIR="${SEGTWO_SHA:+$WORK/target-$SHA-tiervec-$SEGTWO_SHA}"
SRC3="$WORK/src-$SHA-tiervec-$VAMANA_SHA"
export VAMANA_TARGET_DIR="${VAMANA_SHA:+$WORK/target-$SHA-tiervec-$VAMANA_SHA}"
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

# A core in deep sleep takes 65 to 130 us to wake (EX63), and how deep it sleeps follows from what else the host runs: every timed run holds the
# kernel to light sleep (at most 10 us to wake, MMDBBench's value). KIT_LATENCY_FILE (a stand-in file, or none) is for a machine without the right
# to set it: such a run is never counted
LATENCY="${KIT_LATENCY_FILE:-/dev/cpu_dma_latency}"
latency() { [ "$LATENCY" = none ] && echo unset || od -An -t d4 -N4 "$LATENCY" | tr -d ' '; }
# holds the limit for as long as this script has the file open. The value is written as hex text in one write: of the 4 bytes of a binary 10,
# the first is a newline, which bash writes by itself and the kernel refuses
hold_awake() {
    [ "$LATENCY" != none ] || return 0
    [ -r "$LATENCY" ] && [ -w "$LATENCY" ] || { say "cannot open $LATENCY: light sleep cannot be held on this host"; exit 4; }
    exec 3> "$LATENCY"
    printf 0x0000000a >&3 || { say "$LATENCY did not take the limit"; exit 4; }
    # a stand-in file holds the text itself, not a number of microseconds
    [ "$LATENCY" != /dev/cpu_dma_latency ] || [ "$(latency)" -le 10 ] || { say "the wake-up limit is $(latency) us, not 10 or less"; exit 4; }
}
# the sleep states of two CPUs of the job: cpu, state, name, times entered, microseconds in it
cstates() {
    local c s
    for c in $(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status | awk -v RS=, -F- '{ for (i = $1 + 0; i <= ($2 == "" ? $1 : $2) + 0; i++) if (n++ < 2) print i }'); do
        for s in /sys/devices/system/cpu/cpu"$c"/cpuidle/state*; do
            [ ! -r "$s/name" ] || echo "cpu$c ${s##*/} $(cat "$s/name") $(cat "$s/usage") $(cat "$s/time")"
        done
    done
}
# engines.tsv holds the library test's picks: a difference stops the label
picks() {
    local rc=0
    [ "$(cat "$CARGO_TARGET_DIR/onegraph" 2> /dev/null)" = "$ONEGRAPH_SHA" ] || { say "ONEGRAPH_SHA is not the one that was built: run the label build"; exit 4; }
    uv run --no-project python -I "$SRC/picks.py" check "$ENGINES_FILE" 2>&1 | tee -a "$R/console.txt" || rc=$?
    [ "$rc" != 4 ] || say "engines.tsv or the adapters are not those of the library test"
    [ "$rc" = 0 ] || { say "picks.py check: exit $rc"; exit 4; }
}

# the same harness and adapters on another commit's rust/
beside() { # commit tree target
    [ -d "$2/.git" ] || git clone -q "$REPO" "$2"
    git -C "$2" fetch -q origin
    git -C "$2" checkout -qf "$SHA"
    rm -rf "$2/rust" "$2/research/338-vector-manifest"
    git -C "$2" checkout -q "$1" -- rust research/338-vector-manifest
    TIERVEC_COMMIT="$1" CARGO_TARGET_DIR="$3" bash "$2/research/752-db-test/kit.sh" build-tiervec >> "$R/console.txt" 2>&1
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
    local run=("$ENGINE_BIN" run "${ARGS_MIX[@]}" --engine "$e" --dir "$w" --out "$out" "${ARGS[@]}" "$@")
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
    uv run --no-project python -c '
import random, sys
engines, mixes, core = sys.argv[1].split(), sys.argv[2].split(), sys.argv[3]
pair, lanes = sys.argv[4] == "1", int(sys.argv[5])
# ONCE: engines that run once a mix, on their own line beside the first round, never as part of a pair
once = [e for e in sys.argv[6].split() if e in engines]
engines = [e for e in engines if e not in once]
together = ["none", "vec1"] if pair and {"none", "vec1"} <= set(engines) else []
lines, odd, flat = [], {m: [] for m in mixes}, []
for r in (1, 2, 3):
    for mix in mixes:
        rest = [e for e in engines if e not in together]
        order = random.Random(f"{r}-{mix}").sample(rest, len(rest))
        if not pair:
            flat += [f"{e}-{mix}-{core}-r{r}" for e in order]
            continue
        odd[mix] += [f"{order.pop()}-{mix}-{core}-r{r}"] if len(order) % 2 else []
        round_lines = [[f"{e}-{mix}-{core}-r{r}" for e in order[i:i + 2]] for i in range(0, len(order), 2)]
        if together:
            at = random.Random(f"{r}-{mix}-together").randrange(len(round_lines) + 1)
            round_lines.insert(at, [f"{e}-{mix}-{core}-r{r}" for e in together])
        lines += round_lines + ([[f"{e}-{mix}-{core}-r1"] for e in once] if r == 1 else [])
# the leftovers are paired inside their mix: the two streams of a pair are the same length
lines += [o[i:i + 2] for o in odd.values() for i in range(0, len(o), 2)] if pair else [[f"{e}-{m}-{core}-r1"] for e in once for m in mixes] + [flat[i:i + lanes] for i in range(0, len(flat), lanes)]
if not engines and not once:
    sys.exit("RUN_ENGINES is empty")
for single in [line[0] for line in lines if pair and len(line) == 1 and line[0].rsplit("-", 3)[0] not in once]:
    print(f"# {single} has no partner: start it with KIT_PARTNER=<a counted label of this order and the same mix, not one of ONCE>, and that label with KIT_FILLER=1 KIT_PARTNER={single}")
for line in lines:
    print(*line)
' "$RUN_ENGINES" "$MIXES" "${CORE:-p}" "$PAIR" "$LANES" "${ONCE:-}" > "$R/order.body" || { say "no order: see the message above"; exit 3; }
    [ "$PAIR" != 1 ] || [ "$LANES" = 2 ] || { say "PAIR=1 takes LANES=2"; exit 3; }
    {
        echo "# $PLACE: lines of $LANES runs, in the order to start them; how many go side by side follows from the load and the memory"
        cat "$R/order.body"
    } | tee "$R/order-${CORE:-p}.txt"
    rm "$R/order.body"
    ;;
build)
    jobs="${HUMEM_HOST_CPU:-2}" jobs="${jobs%.*}" # one compiler for each core of the claim; one for each core of the host needs more memory than the claim
    export CARGO_BUILD_JOBS="$jobs" CMAKE_BUILD_PARALLEL_LEVEL="$jobs" JOBS="$jobs"
    [ -d "$WORK/src-$SHA/.git" ] || git clone -q "$REPO" "$WORK/src-$SHA"
    # SHA's harness over ONEGRAPH_SHA's tiervec: changing that one line of config.env before the first run is enough
    rm -f "$CARGO_TARGET_DIR/onegraph" # a build that fails leaves no mark
    git -C "$WORK/src-$SHA" fetch -q origin
    git -C "$WORK/src-$SHA" checkout -qf "$SHA"
    rm -rf "$WORK/src-$SHA/rust" "$WORK/src-$SHA/research/338-vector-manifest"
    git -C "$WORK/src-$SHA" checkout -q "$ONEGRAPH_SHA" -- rust research/338-vector-manifest
    TIERVEC_COMMIT="$ONEGRAPH_SHA" FAISS_ROOT="$WORK/faiss" bash "$SRC/kit.sh" build >> "$R/console.txt" 2>&1
    echo "$ONEGRAPH_SHA" > "$CARGO_TARGET_DIR/onegraph"
    [ -z "$SEGTWO_SHA" ] || beside "$SEGTWO_SHA" "$SRC2" "$SEGTWO_TARGET_DIR"
    [ -z "$VAMANA_SHA" ] || beside "$VAMANA_SHA" "$SRC3" "$VAMANA_TARGET_DIR"
    picks
    ;;
data)
    need "$BIN" build
    if [ -n "${DATA_IN:-}" ]; then
        # nothing is made: the files are read where they are, and their sums must be what their maker wrote
        { (cd "$DATA" && sha256sum --strict -c pool.sha256) && (cd "$DATA/aging" && sha256sum --strict -c truth.sha256); } >> "$R/console.txt" 2>&1 ||
            { say "the files under $DATA_IN are missing or changed"; exit 4; }
        touch "$WORK/data-checked-$SHA"
    elif [ -f "$DATA/done" ]; then
        # made before from the same inputs (the folder's name is their key); checked by its sums where its maker wrote them
        [ ! -f "$DATA/data.sha256" ] || (cd "$DATA" && sha256sum --quiet --strict -c data.sha256) >> "$R/console.txt" 2>&1 ||
            { say "the data under $DATA changed: remove that folder and run data again"; exit 4; }
        say "data reused: made before under $DATA"
    else
        generate >> "$R/console.txt" 2>&1
        (cd "$DATA" && find . -type f ! -path './smoke/*' ! -name done ! -name data.sha256 -print0 | sort -z | xargs -0 sha256sum > data.sha256)
        touch "$DATA/done"
    fi
    ;;
smoke)
    need "$DONE" data
    need_throttle
    # a host that cannot hold light sleep shows here, not at the first timed run
    hold_awake
    exec 3>&-
    picks
    # small streams on rows of the first 1,000,000, every engine (SMOKE_ENGINES: only these), the sampler outside the program comparing its figures
    N=5000 WRITE_OPS=4000 AGING_OPS=20000 SETTLE=3000 FIRST_ROW=0 DATA="$SMOKE_DATA"
    [ "$REUSE_AFTER" = 0 ] || REUSE_AFTER=1000
    generate >> "$R/console.txt" 2>&1
    failed=0
    # shellcheck source=../../engines.sh
    . "$SRC/engines.sh"
    for e in ${SMOKE_ENGINES:-$ENGINES_ALL}; do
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
    # WAVE1: the folder of the first kit, whose counted runs are read into the same tables
    roots=("$HERE")
    if [ -n "${WAVE1:-}" ]; then
        [ -d "$WAVE1/results" ] || { say "no results under $WAVE1"; exit 4; }
        roots=("$WAVE1" "$HERE")
    fi
    for mix in $MIXES; do
        for c in p e; do
            # counted runs only: a label without RAN has not passed every check
            files=()
            for k in "${roots[@]}"; do
                for d in "$k"/results/*-"$mix"-"$c"-r*/; do
                    [ ! -f "$d/RAN" ] || files+=("${d}result.jsonl")
                done
            done
            [ "${#files[@]}" != 0 ] || continue
            { echo "## $mix, $c cores" && uv run --no-project python "$SRC/summary.py" "${files[@]}" 2>&1; } | tee -a "$R/summary.md"
        done
    done
    for k in "${roots[@]}"; do
        # with two folders, the same label may be in both
        in=
        [ "${#roots[@]}" = 1 ] || in=" in ${k##*/}"
        for d in "$k"/results/*/; do
            [ ! -f "$d/RAN" ] || continue
            f=("$d"FAILED-*)
            [ ! -f "${f[0]}" ] || echo "failed and never counted: $(basename "$d")$in (${#f[@]} attempts)" | tee -a "$R/summary.md"
            x=("$d"result.refused-*)
            [ ! -f "${x[0]}" ] || echo "refused (late reads, no partner, or no light sleep), never counted: $(basename "$d")$in (${#x[@]} attempts)" | tee -a "$R/summary.md"
            t=("$d"result.throttled-*)
            [ ! -f "${t[0]}" ] || echo "throttled by heat and never counted: $(basename "$d")$in (${#t[@]} attempts)" | tee -a "$R/summary.md"
            # stopped or killed before the kit could say why
            [ -f "${f[0]}" ] || [ -f "${t[0]}" ] || [ -f "${x[0]}" ] || [ ! -f "$d/HOST" ] || echo "not finished, not counted: $(basename "$d")$in" | tee -a "$R/summary.md"
        done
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
    # which kit folder of one table the run is of (none: the first)
    rm -f "$R/WAVE"
    [ -z "${WAVE:-}" ] || echo "$WAVE" > "$R/WAVE"
    { nproc && grep Cpus_allowed_list /proc/self/status && uname -r; } > "$R/env.txt"
    # the job's limits, which every counted run of a table must share
    cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
    echo "cpus=$(nproc) cpu.max=$(cat "$cg/cpu.max" 2> /dev/null | tr ' ' '/') memory.max=$(cat "$cg/memory.max" 2> /dev/null)" > "$R/limits.txt"
    kills=$KILLS
    [ "$engine" != none ] || kills=0
    pair=()
    if [ "$PAIR" = 1 ] && [[ " ${ONCE:-} " != *" $engine "* ]]; then
        # the other label of this one's line in the order (KIT_PARTNER for a rerun: both runs name each other)
        order="$HERE/results/order/order-${BASH_REMATCH[3]}.txt"
        partner="${KIT_PARTNER:-$([ ! -f "$order" ] || awk -v me="$OUT" '!/^#/ && NF == 2 && ($1 == me || $2 == me) { print ($1 == me ? $2 : $1); exit }' "$order")}"
        [ -n "$partner" ] || { say "no partner for $OUT: run the label order first, or set KIT_PARTNER"; exit 4; }
        [[ " ${ONCE:-} " != *" ${partner%-*-*-r*} "* ]] || { say "$partner runs alone (ONCE) and cannot be a partner"; exit 4; }
        pair=(--pair "$WORK/pair/$(printf '%s\n' "$OUT" "$partner" | sort | paste -sd+)" --me "$OUT" --partner "$partner")
    fi
    hold_awake
    { echo "cpu_dma_latency at start: $(latency)" && echo "cstates before:" && cstates; } >> "$R/env.txt"
    rm -f "$R/latency.tsv"
    # the same rule for every engine: a run whose package was throttled by heat for more than 1% of its measured time is not counted
    (
        trap 'kill "${s:-}" 2> /dev/null; exit 0' TERM
        n=0
        while :; do
            [ $((n++ % 12)) != 0 ] || printf '%(%s)T %s\n' -1 "$(latency)" >> "$R/latency.tsv" # once a minute
            read -r ms < "$THROTTLE"
            printf '%(%s)T %s\n' -1 "$ms"
            sleep 5 &
            s=$!
            wait "$s"
        done
    ) 3>&- > "$R/throttle.tsv" &
    sampler=$!
    trap 'kill "$sampler" 2> /dev/null || true' EXIT
    read -r before < "$THROTTLE"
    start=$(date +%s.%N)
    load_start=$(cut -d' ' -f1 /proc/loadavg)
    rc=0
    one "$engine" "$mix" "$R/result.jsonl" --kills "$kills" ${pair[@]+"${pair[@]}"} 3>&- || rc=$?
    end=$(date +%s.%N)
    read -r after < "$THROTTLE"
    kill "$sampler" 2> /dev/null || true
    printf '%(%s)T %s\n' -1 "$(latency)" >> "$R/latency.tsv"
    { echo "cpu_dma_latency at end: $(latency)" && echo "cstates after:" && cstates; } >> "$R/env.txt"
    measured=$(awk -v a="$start" -v b="$end" 'BEGIN { printf "%.1f", b - a }')
    # the waits for the partner of a pair are not measured time, and throttling inside them is not the run's (the heat limit is a share)
    heat=$((after - before))
    if [ "$rc" = 0 ] && [ "$PAIR" = 1 ]; then
        read -r waited_s waited_ms < <(uv run --no-project python -I "$SRC/summary.py" waited "$R/result.jsonl" "$R/throttle.tsv")
        measured=$(awk -v m="$measured" -v w="$waited_s" 'BEGIN { printf "%.1f", m - w }')
        heat=$((heat - waited_ms))
    fi
    echo "package_throttle_ms=$heat measured_s=$measured load_start=$load_start load_end=$(cut -d' ' -f1 /proc/loadavg)" > "$R/throttle.txt"
    [ "$rc" = 0 ] || { echo "exit $rc" > "$R/FAILED-${end%.*}"; say "the program failed"; exit 3; }
    if awk -v ms="$heat" -v s="$measured" 'BEGIN { exit !(ms / 1000 > 0.01 * s) }'; then
        mv "$R/result.jsonl" "$R/result.throttled-${end%.*}.jsonl"
        say "NOT COUNTED: the package was throttled by heat for $heat ms of $measured s; run this label again"
        exit 5
    fi
    if [ -n "${KIT_LATENCY_FILE:-}" ] || ! awk '$2 !~ /^-?[0-9]+$/ || $2 > 10 { bad = 1 } END { exit bad || !NR }' "$R/latency.tsv"; then
        mv "$R/result.jsonl" "$R/result.refused-${end%.*}.jsonl"
        say "NOT COUNTED: light sleep was not held for the whole run (latency.tsv, KIT_LATENCY_FILE); run this label again"
        exit 5
    fi
    why=0 reasons=
    # a filler is never counted, so nothing is asked of it
    [ -n "${KIT_FILLER:-}" ] || reasons=$(uv run --no-project python -I "$SRC/summary.py" why "$R/result.jsonl") || why=$?
    if [ "$why" != 0 ]; then
        mv "$R/result.jsonl" "$R/result.refused-${end%.*}.jsonl"
        say "NOT COUNTED: ${reasons:-summary.py why: exit $why}; run this label again"
        exit 5
    fi
    [ -n "${KIT_FILLER:-}" ] || echo "$SHA" > "$R/RAN"
    ;;
esac
