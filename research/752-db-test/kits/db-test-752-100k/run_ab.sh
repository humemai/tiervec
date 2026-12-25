#!/usr/bin/env bash
# The database test at 100,000 rows (README.txt). The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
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
DATA="$WORK/data-$SHA-n$N-w$WRITE_OPS-a$AGING_OPS"
BIN="$CARGO_TARGET_DIR/release/dbtest"
say() { echo "$*" | tee -a "$R/console.txt"; }
need() { [ -f "$1" ] || { say "missing $1: run the label $2 first"; exit 4; }; }

common() { # mix
    if [ "$1" = write ]; then
        ARGS_MIX=(--pool "$POOL_SOURCE" --queries "$QUERIES" --truth-dir "$DATA/write" --n "$N" --ops "$WRITE_OPS" --seed "$SEED" --mix write)
    else
        ARGS_MIX=(--pool "$DATA/aging-pool.bin" --queries "$QUERIES" --truth-dir "$DATA/aging" --n "$N" --ops "$AGING_OPS" --settle-ops "$SETTLE" --seed "$SEED" --mix aging)
    fi
}
one() { # engine mix out [extra arguments of dbtest run]
    local e="$1" mix="$2" out="$3" w="$WORK/run-$OUT"
    shift 3
    # shellcheck source=../../engines.sh
    adapters="$SRC/../752-core-bakeoff/adapters" && . "$SRC/engines.sh"
    engine_args "$e"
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
    mkdir -p "$DATA/write" "$DATA/aging"
    common write
    "$BIN" gen "${ARGS_MIX[@]}" >> "$R/console.txt" 2>&1
    "$BIN" aging-pool --pool "$POOL_SOURCE" --out "$DATA/aging-pool.bin" --n "$N" --ops "$AGING_OPS" --settle-ops "$SETTLE" --seed "$SEED" >> "$R/console.txt" 2>&1
    common aging
    "$BIN" gen "${ARGS_MIX[@]}" >> "$R/console.txt" 2>&1
    touch "$DATA/done"
    ;;
smoke)
    need "$DATA/done" data
    # small streams, every engine, the sampler outside the program comparing its figures
    N=5000 WRITE_OPS=4000 AGING_OPS=20000 SETTLE=3000 DATA="$DATA/smoke"
    mkdir -p "$DATA/write" "$DATA/aging"
    common write
    "$BIN" gen "${ARGS_MIX[@]}" >> "$R/console.txt" 2>&1
    "$BIN" aging-pool --pool "$POOL_SOURCE" --out "$DATA/aging-pool.bin" --n "$N" --ops "$AGING_OPS" --settle-ops "$SETTLE" --seed "$SEED" >> "$R/console.txt" 2>&1
    common aging
    "$BIN" gen "${ARGS_MIX[@]}" >> "$R/console.txt" 2>&1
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
    one "$engine" "$mix" "$R/result.jsonl" --kills "$kills" || { say "the program failed"; exit 3; }
    echo "$SHA" > "$R/RAN"
    ;;
esac
