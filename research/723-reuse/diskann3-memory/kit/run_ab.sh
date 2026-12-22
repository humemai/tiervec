#!/usr/bin/env bash
# The update test of humemai/tiervec#723 for DiskANN3 with 8-bit codes in RAM, a change log in SQLite, and a snapshot file
# (research/723-reuse/diskann3-memory). The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
#   build                  clone at the pin and build the program (untimed)
#   smoke                  the correctness tests (cosine, L2) and both mixes at 20,000 rows: rows scored, no deleted row returned (untimed)
#   truth-<size>-<mix>     the exact answers of one stream (untimed)
#   <size>-<mix>-<apply>   one run: load, choice of the effort, the stream at 200 operations per second, then the open time of the
#                          database it leaves; on exactly 4 cores that nothing else uses (timed). size 100k 1m, mix write read,
#                          apply commit (the writer updates the graph in the write call) or background (a thread)
#   summary                the table of every run
# Results: results/$OUT/{result.jsonl, open.json, console.txt, env.txt}.
# Exit: 0 ran (the table says whether the limits are met), 2 usage or SHA256SUMS, 3 the program failed, 4 precondition, 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
R="$HERE/results/$OUT"; mkdir -p "$R" "$WORK/tmp"
export TMPDIR="$WORK/tmp" CARGO_BUILD_JOBS=4
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
{ date -Is; hostname; echo "label $OUT sha $TIERVEC_SHA cpus $allowed"; cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; } >> "$R/env.txt"
SRC="$WORK/tiervec"; C="$SRC/research/723-reuse/diskann3-memory"; BIN="$C/target/release/diskann3-memory-proto"
fail() { echo "FINAL FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-3}"; }
case "$OUT" in
    build | smoke | summary | truth-100k-write | truth-100k-read | truth-1m-write | truth-1m-read) ;;
    100k-write-commit | 100k-read-commit | 1m-write-commit | 1m-read-commit) ;;
    100k-write-background | 100k-read-background | 1m-write-background | 1m-read-background) ;;
    *) echo "unknown OUT $OUT" >&2; exit 2 ;;
esac
if [ "$OUT" = build ]; then
    [ -d "$SRC/.git" ] || git clone -q "$TIERVEC_REPO" "$SRC"
    git -C "$SRC" fetch -q origin; git -C "$SRC" checkout -q --detach "$TIERVEC_SHA"
    [ -z "$(git -C "$SRC" status --porcelain --untracked-files=no)" ] || fail "edited files in $SRC: the build would not be the pin" 4
    # from the crate's folder: its rust-toolchain.toml names the compiler
    (cd "$C" && CARGO_TARGET_DIR="$C/target" KIT_PIN="$TIERVEC_SHA" cargo build --release --locked) > "$R/build.log" 2>&1 || { tail -n 30 "$R/build.log"; fail build; }
    echo "$TIERVEC_SHA" > "$WORK/BUILT"; echo "FINAL PASS build" | tee -a "$R/console.txt"; exit 0
fi
[ "$(cat "$WORK/BUILT" 2> /dev/null)" = "$TIERVEC_SHA" ] || fail "not built at $TIERVEC_SHA: run OUT=build" 4
export KIT_PIN_EXPECT="$TIERVEC_SHA"
[ -s "$POOL" ] && [ -s "$QUERIES" ] || fail "pool or queries missing: $POOL $QUERIES" 4
# settings.tsv: size, rows, operations of the write mix, of the read mix, SQLite page cache in MiB
field() { awk -F'\t' -v s="$1" -v f="$2" '$1==s{print $f}' settings.tsv; }
ops_of() { if [ "$2" = write ]; then field "$1" 3; else field "$1" 4; fi; }
truth_of() { echo "$WORK/truth-$2-$(field "$1" 2)-$(ops_of "$1" "$2").bin"; }
gen() { # n ops mix out
    "$BIN" gen --metric "$METRIC" --pool "$POOL" --queries "$QUERIES" --n "$1" --ops "$2" --mix "$3" --seed 1 --out "$4" >> "$R/console.txt" 2>&1
}
run() { # n ops mix truth rate outdir; the database stays in $w until the open time is read
    "$BIN" stream --metric "$METRIC" --arm dkm --n "$1" --ops "$2" --mix "$3" --rate "$5" --pool "$POOL" --queries "$QUERIES" --truth "$4" \
        --work "$w" --out "$6/result.jsonl" >> "$R/console.txt" 2>&1 &&
        "$BIN" opentime --metric "$METRIC" --db "$w/dkm-$3-$1-r1.db" | tee -a "$R/console.txt" >> "$6/open.json"
}
case "$OUT" in
    truth-*)
        x="${OUT#truth-}"; size="${x%-*}"; mix="${x#*-}"; t="$(truth_of "$size" "$mix")"
        gen "$(field "$size" 2)" "$(ops_of "$size" "$mix")" "$mix" "$t.tmp" || fail truth
        mv "$t.tmp" "$t" ;;
    smoke)
        w="$WORK/run/smoke"; rm -rf "$w"; mkdir -p "$w"; : > "$R/result.jsonl"; : > "$R/open.json"
        for m in cos l2; do
            for a in commit background; do
                "$BIN" test --metric "$m" --apply "$a" --pool "$POOL" --work "$w/test-$m-$a" --n "$SMOKE_TEST_N" --kills 12 > "$R/test-$m-$a.txt" 2>> "$R/console.txt" || fail "tests $m $a"
            done
        done
        for mix in write read; do
            gen "$SMOKE_N" "$SMOKE_OPS" "$mix" "$w/truth-$mix.bin" || fail "smoke truth $mix"
            for a in commit background; do
                export DKM_APPLY="$a"
                run "$SMOKE_N" "$SMOKE_OPS" "$mix" "$w/truth-$mix.bin" 200 "$R" || fail "smoke $mix $a"
            done
        done
        [ "$(wc -l < "$R/result.jsonl")" = 4 ] || fail "smoke has not 4 rows"
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || fail "a deleted row came back"
        ! grep -q '"probe_not_found":[1-9]' "$R/result.jsonl" || fail "a new row was not found"
        [ "$(grep -c '"ops_done":'"$SMOKE_OPS"'[,}]' "$R/result.jsonl")" = 4 ] || fail "a smoke stream did not finish"
        ! grep -q '"errors":[1-9]' "$R/result.jsonl" || fail "the background thread had an error"
        rm -rf "$w" ;;
    summary)
        uv run --no-project python -I "$C/kit/summarize.py" "$HERE"/results/*-commit "$HERE"/results/*-background > "$R/table.md" || fail summary
        cat "$R/table.md" ;;
    *)
        IFS=- read -r size mix apply <<< "$OUT"; export DKM_APPLY="$apply"
        t="$(truth_of "$size" "$mix")"; [ -s "$t" ] || fail "no truth: run OUT=truth-$size-$mix" 4
        [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || fail "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
        count=0; for part in ${allowed//,/ }; do count=$((count + ${part#*-} - ${part%-*} + 1)); done
        [ "$count" = 4 ] || fail "$count cpus given, the run takes 4" 5
        export DK_CACHE_MIB; DK_CACHE_MIB="$(field "$size" 5)"
        w="$WORK/run/$OUT"; rm -rf "$w"; mkdir -p "$w"; : > "$R/result.jsonl"; : > "$R/open.json"
        run "$(field "$size" 2)" "$(ops_of "$size" "$mix")" "$mix" "$t" 200 "$R" || { rm -rf "$w"; fail "$OUT"; }
        ls -l "$w" >> "$R/console.txt"; rm -rf "$w"
        [ "$(wc -l < "$R/result.jsonl")" = 1 ] || fail "no result row"
        uv run --no-project python -I "$C/kit/summarize.py" "$R" | tee -a "$R/console.txt" ;;
esac
echo "FINAL PASS $OUT" | tee -a "$R/console.txt"
