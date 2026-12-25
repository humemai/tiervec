#!/usr/bin/env bash
# qdrant-own against qdrant (the common way) on one write stream (README.txt). Start it as `bash ./run_ab.sh` with OUT=<label>.
# Exit: 0 done, 2 usage, 3 the program failed, 4 precondition.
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
RESEARCH="$WORK/src-$SHA/research"
SRC="$RESEARCH/752-db-test"
BIN="$CARGO_TARGET_DIR/release/dbtest"
DATA="$WORK/data-$(printf '%s' "$N $OPS $SEED $FIRST_ROW $QUERY_RANGES $POOL_SOURCE $QUERY_SOURCE" | sha256sum | cut -c1-16)"
say() { echo "$*" | tee -a "$R/console.txt"; }
need() { [ -f "$1" ] || { say "missing $1: run the label $2 first"; exit 4; }; }
args=(--pool "$DATA/pool.bin" --queries "$DATA/queries.bin" --truth-dir "$DATA/truth" --n "$N" --ops "$OPS" --seed "$SEED" --mix write)

case "$OUT" in
build)
    jobs="${HUMEM_HOST_CPU:-2}" jobs="${jobs%.*}"
    export CARGO_BUILD_JOBS="$jobs"
    [ -d "$WORK/src-$SHA/.git" ] || git clone -q "$REPO" "$WORK/src-$SHA"
    git -C "$WORK/src-$SHA" checkout -q "$SHA"
    (cd "$RESEARCH/752-core-bakeoff/adapters/qdrant" && cargo build --release --locked --target-dir "$CARGO_TARGET_DIR/adapter") >> "$R/console.txt" 2>&1
    (cd "$SRC" && cargo build --release --locked) >> "$R/console.txt" 2>&1
    ;;
data)
    need "$BIN" build
    mkdir -p "$DATA/truth"
    "$BIN" slice --in "$QUERY_SOURCE" --ranges "$QUERY_RANGES" --out "$DATA/queries.bin" >> "$R/console.txt" 2>&1
    "$BIN" slice --in "$POOL_SOURCE" --ranges "$FIRST_ROW:$((N + OPS))" --out "$DATA/pool.bin" >> "$R/console.txt" 2>&1
    "$BIN" gen "${args[@]}" >> "$R/console.txt" 2>&1
    touch "$DATA/done"
    ;;
summary)
    uv run --no-project python -I "$HERE/summary.py" "$HERE"/results/*-r*/result.jsonl | tee "$R/summary.md"
    ;;
*)
    [[ "$OUT" =~ ^(qdrant|qdrant-own)-r([1-5])$ ]] || { say "bad label $OUT"; exit 2; }
    engine="${BASH_REMATCH[1]}"
    [ ! -f "$R/RAN" ] || { say "$OUT has a counted run already"; exit 2; }
    need "$DATA/done" data
    export ENGINES_FILE="$SRC/engines.tsv" adapters="$RESEARCH/752-core-bakeoff/adapters" engines_dir="$SRC"
    # shellcheck source=../../engines.sh
    . "$SRC/engines.sh"
    engine_args "$engine"
    hostname > "$R/HOST"
    rm -f "$R/result.jsonl"
    rc=0
    "$BIN" run "${args[@]}" --first-build no --kills "$KILLS" --engine "$engine" --dir "$WORK/run-$OUT" --out "$R/result.jsonl" "${ARGS[@]}" >> "$R/console.txt" 2>&1 || rc=$?
    rm -rf "${WORK:?}/run-$OUT"
    [ "$rc" = 0 ] || { say "the program failed ($rc)"; exit 3; }
    echo "$SHA" > "$R/RAN"
    ;;
esac
