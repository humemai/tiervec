#!/usr/bin/env bash
# Does the reused aging stream (--reuse-after) change recall, search time, or CPU against the fresh one? (humemai/tiervec#752). The Worker
# starts it as `bash ./run_ab.sh` with OUT=<label>.
#   build                    driver and DiskANN3 adapter (DRIVER_SHA), tiervec (version.env), their conformance (untimed)
#   data                     the aging pool files, fresh and reused (untimed)
#   truth-fresh, truth-reuse the exact answers of each stream, and the tuning queries' answers beside them (untimed)
#   smoke                    both libraries on both streams at a small size (untimed)
#   <lib>-<form>-p-r1..r3    a timed run: lib diskann3 or tiervec, form fresh or reuse
#   summary                  results/summary/summary.md: medians of each form and the difference (untimed)
# Results: results/$OUT/{result.jsonl, console.txt, env.txt, RAN}. Exit: 0 ran, 2 usage or SHA256SUMS, 3 the program failed, 4 precondition.
# shellcheck disable=SC2153,SC2086
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "bad label $OUT" >&2; exit 2; }
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; . ./version.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
unset CARGO_TARGET_DIR
R="$HERE/results/$OUT"; mkdir -p "$R"
fail() { echo "REUSE-CHECK FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-3}"; }
mkdir -p "$WORK/tmp"
case "$(stat -f -c %T "$WORK")" in tmpfs | ramfs) fail "WORK is in memory ($WORK)" 4 ;; esac
export TMPDIR="$WORK/tmp"
if [ "$OUT" = summary ]; then
    uv run --no-project python -I summary.py "$HERE/results" > "$R/summary.md" || fail "summary"
    cat "$R/summary.md"; exit 0
fi
[[ "$TIERVEC_COMMIT" =~ ^[0-9a-f]{40}$ && "$TIERVEC_PARAMS" == \{*\} ]] || fail "version.env: give TIERVEC_COMMIT (40 hex digits) and TIERVEC_PARAMS (JSON)" 2
BUILD="$WORK/build-$DRIVER_SHA-$TIERVEC_COMMIT"
BAKE="$BUILD/driver/research/752-core-bakeoff"; D="$BAKE/target/release/bakeoff"
DSO="$BAKE/adapters/diskann3/target/release/libbk_diskann3.so"
TSO="$BUILD/tiervec/research/752-core-bakeoff/adapters/tiervec/target/release/libbk_tiervec.so"
so_of() { if [ "$1" = tiervec ]; then echo "$TSO"; else echo "$DSO"; fi; }
params_of() { if [ "$1" = tiervec ]; then echo "$TIERVEC_PARAMS"; else echo "$DISKANN3_PARAMS"; fi; }
built() { [ -f "$BUILD/BUILT" ] || fail "no build: run OUT=build first" 4; }
env_txt() { { date -u; uname -r; nproc; sed -n 's/^Cpus_allowed_list:/cpus/p' /proc/self/status; cat /proc/loadavg; env | grep '^KIT_' || true
    echo "driver $DRIVER_SHA tiervec $TIERVEC_COMMIT $TIERVEC_PARAMS"; } > "$R/env.txt"; }

# sizes of a stream: the main one, or the smoke's
size() { # main|smoke
    if [ "$1" = smoke ]; then n=$SMOKE_N ops=$SMOKE_OPS settle=$SMOKE_SETTLE d=$SMOKE_REUSE_AFTER
    else n=$N ops=$OPS settle=$SETTLE d=$REUSE_AFTER; fi
    S="$WORK/streams/$n-$ops-$SEED-$settle-$FIRST_ROW-$d-$DRIVER_SHA"; mkdir -p "$S"
}
reuse_arg() { if [ "$1" = reuse ]; then echo "--reuse-after $d"; fi; }
pool() { # form
    local o="$S/pool-$1.bin"
    [ -s "$o" ] && return 0
    "$D" aging-pool --pool "$POOL_SOURCE" --first-row "$FIRST_ROW" --out "$o.tmp" --n "$n" --ops "$ops" --seed "$SEED" --settle-ops "$settle" $(reuse_arg "$1") >> "$R/console.txt" 2>&1 || fail "aging-pool $1"
    mv "$o.tmp" "$o"
}
truth() { # form
    local t="$S/truth-$1.bin"
    [ -s "$t" ] && [ -s "$t.tune" ] && return 0
    [ -s "$S/pool-$1.bin" ] || fail "no pool: run OUT=data first" 4
    "$D" gen --pool "$S/pool-$1.bin" --queries "$QUERIES" --n "$n" --ops "$ops" --seed "$SEED" --mix aging --metric cos --settle-ops "$settle" $(reuse_arg "$1") \
        --exact-threads "$EXACT_THREADS" $RANGES --out "$t" >> "$R/console.txt" 2>&1 || fail "gen $1"
}
run() { # lib form label outdir
    local t="$S/truth-$2.bin" w="$WORK/run/$3"
    [ -s "$t" ] && [ -s "$t.tune" ] || fail "no truth: run OUT=truth-$2 first" 4
    rm -rf "$w"; mkdir -p "$w"
    # the pool in the page cache, so that no run waits for the disk for a row that another found in memory
    cat "$S/pool-$2.bin" > /dev/null
    TMPDIR="$w" "$D" run --adapter "$(so_of "$1")" --pool "$S/pool-$2.bin" --queries "$QUERIES" --truth "$t" --n "$n" --ops "$ops" --seed "$SEED" --mix aging --metric cos \
        --threads "$THREADS" --effort-grid "$EFFORT_GRID" $RANGES --exact-threads "$EXACT_THREADS" --live-rows-dir "$S/live" \
        --label "$3" --params "$(params_of "$1")" --work "$w" --out "$4/result.jsonl" >> "$4/console.txt" 2>&1
    local rc=$?
    rm -rf "$w"
    return $rc
}

case "$OUT" in
build)
    SRC="$WORK/src"
    [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC" || fail "cannot clone $REPO" 4
    git -C "$SRC" fetch -q origin || fail "cannot fetch" 4
    export_at() { # commit folder paths...
        local c=$1 to=$2; shift 2
        git -C "$SRC" cat-file -e "$c^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$c" || fail "commit $c is not on GitHub"
        rm -rf "$to"; mkdir -p "$to"
        git -C "$SRC" archive "$c" "$@" | tar -x -C "$to" || fail "sources at $c"
    }
    export_at "$DRIVER_SHA" "$BUILD/driver" research/752-core-bakeoff research/stream-common
    # tiervec's library at its commit, under the adapter of DRIVER_SHA: an older commit has an older adapter, built at another CPU level
    export_at "$DRIVER_SHA" "$BUILD/tiervec" research/752-core-bakeoff research/stream-common
    export_at "$TIERVEC_COMMIT" "$BUILD/tiervec-rust" rust
    mv "$BUILD/tiervec-rust/rust" "$BUILD/tiervec/rust"
    { (cd "$BAKE" && cargo build --release --locked) && (cd "$BAKE/adapters/diskann3" && cargo build --release --locked) &&
        (cd "$BUILD/tiervec/research/752-core-bakeoff/adapters/tiervec" && cargo build --release --locked); } >> "$R/console.txt" 2>&1 || fail "cargo build"
    bash "$BAKE/adapters/check-cpu.sh" "$D" "$DSO" "$TSO" > "$R/cpu.txt" 2>&1 || fail "not built at the common CPU level"
    # diskann3 with a scalar codec fails one conformance test by design (bk_add before bk_build), so it is checked in its default form
    "$D" conformance --adapter "$DSO" --work "$WORK/tmp" >> "$R/console.txt" 2>&1 || fail "conformance diskann3"
    "$D" conformance --adapter "$TSO" --work "$WORK/tmp" --params "$TIERVEC_PARAMS" >> "$R/console.txt" 2>&1 || fail "conformance tiervec"
    touch "$BUILD/BUILT"
    ;;
data) built; size main; pool fresh; pool reuse ;;
truth-fresh | truth-reuse) built; size main; truth "${OUT#truth-}" ;;
smoke)
    built; size smoke; env_txt; : > "$R/result.jsonl"
    for form in fresh reuse; do
        pool "$form"; truth "$form"
        for lib in diskann3 tiervec; do run "$lib" "$form" "smoke-$lib-$form" "$R" || fail "smoke $lib $form"; done
    done
    [ "$(grep -c '"result_version":3' "$R/result.jsonl")" = 4 ] || fail "the smoke did not write four lines"
    ;;
diskann3-fresh-p-r[1-3] | diskann3-reuse-p-r[1-3] | tiervec-fresh-p-r[1-3] | tiervec-reuse-p-r[1-3])
    built; size main
    IFS=- read -r lib form _ <<< "$OUT"
    # what the run was made with: a diskann3 run does not depend on tiervec's lines
    V="driver $DRIVER_SHA"
    [ "$lib" != tiervec ] || V="$V tiervec $TIERVEC_COMMIT $TIERVEC_PARAMS"
    if [ -f "$R/RAN" ]; then
        [ "$(tail -n +2 "$R/RAN")" = "$V" ] || fail "results/$OUT was made with another version: move it away first" 4
        echo "already run"; exit 0
    fi
    env_txt; rm -f "$R/result.jsonl"
    run "$lib" "$form" "$OUT" "$R" || fail "run"
    { date -u; echo "$V"; } > "$R/RAN"
    ;;
*) fail "unknown label $OUT" 2 ;;
esac
echo "done $OUT" >> "$R/console.txt"
