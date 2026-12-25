#!/usr/bin/env bash
# The data of the database test at 10,000,000 rows (README.txt). The Worker starts it as `bash ./run_ab.sh` with OUT=<label>:
# build, join, pool, truth, all untimed, one after the other. A label that finished says so and does nothing.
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
mkdir -p "$R" "$WORK/tmp" "$WORK/data/aging"
export TMPDIR="$WORK/tmp" CARGO_TARGET_DIR="$WORK/target-$SHA" CARGO_BUILD_JOBS=4
BIN="$CARGO_TARGET_DIR/release/dbtest"
D="$WORK/data"
JOINED="${KIT_JOINED:-$WORK/joined-10600000.bin}"
say() { echo "$(date -Is) $*" | tee -a "$R/console.txt"; }
die() { say "FAIL $1"; exit "${2:-3}"; }
need() { [ -f "$1" ] || die "missing $1: run the label $2 first" 4; }
free_for() { # bytes: what this label writes, and 2 GB
    local have
    have="$(df --output=avail -B1 "$WORK" | tail -n 1)"
    say "free on the disk of WORK: $have bytes"
    [ "$have" -gt $(($1 + 2000000000)) ] || die "not enough disk for $1 bytes" 4
}
gently=(nice -n 19)
! command -v ionice > /dev/null || gently=(ionice -c 3 "${gently[@]}")

case "$OUT" in
build)
    export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" CMAKE_BUILD_PARALLEL_LEVEL="${CMAKE_BUILD_PARALLEL_LEVEL:-2}" JOBS="${JOBS:-2}" # the claim is 2 cores; one compiler for each core of the host needs more memory than the claim
    free_for 6000000000
    [ -d "$WORK/src-$SHA/.git" ] || { rm -rf "$WORK/src-$SHA"; git clone -q "$REPO" "$WORK/src-$SHA" || die clone; }
    git -C "$WORK/src-$SHA" checkout -q "$SHA" || die "checkout $SHA"
    (cd "$WORK/src-$SHA/research/752-db-test" && "${gently[@]}" cargo build --release --locked) >> "$R/console.txt" 2>&1 || die "cargo build"
    ;;
join)
    [ ! -f "$D/joined.done" ] || [ ! -s "$JOINED" ] || { say "done already"; exit 0; }
    rm -f "$D/joined.done" "$JOINED" "$JOINED.part" # left by an attempt that stopped
    free_for 32563200008
    KIT_DATA_SHA256="$HERE/data.sha256" "${gently[@]}" bash "$HERE/build.sh" "$JOINED" >> "$R/console.txt" 2>&1 || die join
    # copy.py prints the sum of the bytes it wrote, under the name it wrote them to
    sed -n "s|^\([0-9a-f]\{64\}\)  $JOINED\.part\$|\1  $JOINED|p" "$R/console.txt" | tail -n 1 > "$JOINED.sha256"
    [ -s "$JOINED.sha256" ] || die "no sum of the joined file"
    touch "$D/joined.done"
    ;;
pool)
    need "$BIN" build
    [ ! -f "$D/pool.done" ] || { say "done already"; exit 0; }
    need "$JOINED" join
    rm -f "$D/aging-pool.bin" "$D/aging-pool.bin.tmp" # left by an attempt that stopped
    free_for 33900000000
    "$BIN" slice --in "$QUERY_SOURCE" --ranges "$QUERY_RANGES" --out "$D/queries.bin" >> "$R/console.txt" 2>&1 || die slice
    AGING_WRITE_MB_S="$WRITE_MB_S" "${gently[@]}" "$BIN" aging-pool --pool "$JOINED" --first-row 0 --out "$D/aging-pool.bin" \
        --n "$N" --ops "$AGING_OPS" --settle-ops "$SETTLE" --seed "$SEED" --reuse-after "$REUSE_AFTER" >> "$R/console.txt" 2>&1 || die aging-pool
    (cd "$D" && "${gently[@]}" sha256sum aging-pool.bin queries.bin > pool.sha256) || die sha256
    cat "$D/pool.sha256" >> "$R/console.txt"
    touch "$D/pool.done"
    ;;
truth)
    need "$BIN" build
    [ ! -f "$D/truth.done" ] || { say "done already"; exit 0; }
    need "$D/pool.done" pool
    free_for 100000000
    # each finished set of answers stays in data/aging/parts, so that a stopped label goes on from there
    "${gently[@]}" "$BIN" gen --pool "$D/aging-pool.bin" --queries "$D/queries.bin" --truth-dir "$D/aging" --n "$N" --ops "$AGING_OPS" \
        --settle-ops "$SETTLE" --seed "$SEED" --mix aging --reuse-after "$REUSE_AFTER" --exact-threads "$THREADS" >> "$R/console.txt" 2>&1 || die gen
    (cd "$D/aging" && sha256sum truth.bin tune.json key.json stream.json > truth.sha256) || die sha256
    cat "$D/aging/truth.sha256" "$D/aging/stream.json" >> "$R/console.txt"
    touch "$D/truth.done"
    ;;
*) die "unknown label $OUT" 2 ;;
esac
say "done $OUT"
