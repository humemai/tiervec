#!/usr/bin/env bash
# The update test of humemai/tiervec#723 for tiervec's own SQLite adapter (research/723-reuse/diskann3-memory, src/tv.rs), on the stream
# of the DiskANN3 kit dkmem-723-20261223c. The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
#   build                  clone at the pin, check that the stream code is that of the DiskANN3 kit, and build the program (untimed)
#   smoke                  the write mix at 20,000 rows for the four settings: every operation done, no deleted row returned, new rows found,
#                          recall above 0, at least one seal and one merge, the open time after a close (untimed)
#   truth-<size>-<mix>     the exact answers of one stream, compared byte for byte with those of the DiskANN3 kit (untimed)
#   <size>-<mix>-<setting> one run: load, choice of the effort, the stream at 200 operations per second, then the open time of the
#                          database it leaves; with a quota of 4 cores on the cores that the Worker gives (timed). size 100k 1m, mix write
#                          read, setting segments, onegraph (codes only), segments-recheck or onegraph-recheck (codes, rescored from base)
#   summary                one table of every run of this kit and of the DiskANN3 kit
# Results: results/$OUT/{result.jsonl, open.json, console.txt, env.txt}.
# Exit: 0 ran (the table says whether the limits are met), 2 usage or SHA256SUMS, 3 the program failed, 4 precondition, 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
[[ "$TIERVEC_SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "TIERVEC_SHA is not a commit: make the kit with make_kit.sh" >&2; exit 2; }
case "$OUT" in
    build | smoke | summary | truth-100k-write | truth-100k-read | truth-1m-write | truth-1m-read) ;;
    100k-write-segments | 100k-read-segments | 1m-write-segments | 1m-read-segments) ;;
    100k-write-onegraph | 100k-read-onegraph | 1m-write-onegraph | 1m-read-onegraph) ;;
    100k-write-segments-recheck | 100k-read-segments-recheck | 1m-write-segments-recheck | 1m-read-segments-recheck) ;;
    100k-write-onegraph-recheck | 100k-read-onegraph-recheck | 1m-write-onegraph-recheck | 1m-read-onegraph-recheck) ;;
    *) echo "unknown OUT $OUT" >&2; exit 2 ;;
esac
R="$HERE/results/$OUT"; mkdir -p "$R" "$WORK/tmp"
export TMPDIR="$WORK/tmp" CARGO_BUILD_JOBS=4
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
{ date -Is; hostname; echo "label $OUT sha $TIERVEC_SHA cpus $allowed"; cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; } >> "$R/env.txt"
SRC="$WORK/tiervec"; C="$SRC/research/723-reuse/diskann3-memory"; BIN="$C/target/release/diskann3-memory-proto"
fail() { echo "FINAL FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-3}"; }
# the files that make the stream, the pacing, the scorer and the result line: the same bytes as in the DiskANN3 run, or no comparison
STREAM=(research/stream-common/src/data.rs research/stream-common/src/pace.rs research/stream-common/src/score.rs
    research/stream-common/src/proc.rs research/723-reuse/diskann3/src/data.rs research/723-reuse/diskann3/src/run.rs)
if [ "$OUT" = build ]; then
    [ -d "$SRC/.git" ] || git clone -q "$TIERVEC_REPO" "$SRC"
    git -C "$SRC" fetch -q origin
    git -C "$SRC" cat-file -e "$TIERVEC_SHA^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$TIERVEC_SHA"
    git -C "$SRC" cat-file -e "$DKMEM_SHA^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$DKMEM_SHA"
    git -C "$SRC" checkout -q --detach "$TIERVEC_SHA"
    [ -z "$(git -C "$SRC" status --porcelain --untracked-files=no)" ] || fail "edited files in $SRC: the build would not be the pin" 4
    git -C "$SRC" diff --exit-code --stat "$DKMEM_SHA" "$TIERVEC_SHA" -- "${STREAM[@]}" >> "$R/console.txt" || fail "the stream code differs from that of $DKMEM_SHA" 4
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
truth_name() { echo "truth-$2-$(field "$1" 2)-$(ops_of "$1" "$2").bin"; }
gen() { # n ops mix out
    "$BIN" gen --metric "$METRIC" --pool "$POOL" --queries "$QUERIES" --n "$1" --ops "$2" --mix "$3" --seed 1 --out "$4" >> "$R/console.txt" 2>&1
}
run() { # n ops mix truth arm outdir; the database stays in $w until the open time is read
    "$BIN" stream --metric "$METRIC" --arm "$5" --n "$1" --ops "$2" --mix "$3" --rate 200 --pool "$POOL" --queries "$QUERIES" --truth "$4" \
        --work "$w" --out "$6/result.jsonl" >> "$R/console.txt" 2>&1 &&
        "$BIN" opentime --arm "$5" --metric "$METRIC" --db "$w/$5-$3-$1-r1.db" 2>> "$R/console.txt" >> "$6/open.json"
}
arm_of() {
    case "$1" in
        segments) echo tv-segments ;;
        onegraph) echo tv-onegraph-t5000 ;;
        segments-recheck) echo tv-segments-recheck ;;
        onegraph-recheck) echo tv-onegraph-t5000-recheck ;;
        *) return 1 ;;
    esac
}
case "$OUT" in
    truth-*)
        x="${OUT#truth-}"; size="${x%-*}"; mix="${x#*-}"; name="$(truth_name "$size" "$mix")"; t="$WORK/$name"
        gen "$(field "$size" 2)" "$(ops_of "$size" "$mix")" "$mix" "$t.tmp" || fail truth
        if [ -s "$DKMEM_WORK/$name" ]; then
            sha256sum "$t.tmp" "$DKMEM_WORK/$name" | tee -a "$R/console.txt"
            cmp -s "$t.tmp" "$DKMEM_WORK/$name" || fail "the exact answers differ from those of the DiskANN3 kit: $name"
            echo "same as the DiskANN3 kit: $name" | tee -a "$R/console.txt"
        else
            fail "no exact answers of the DiskANN3 kit to compare with: $DKMEM_WORK/$name" 4
        fi
        mv "$t.tmp" "$t" ;;
    smoke)
        w="$WORK/run/smoke"; rm -rf "$w"; mkdir -p "$w"; : > "$R/result.jsonl"; : > "$R/open.json"
        gen "$SMOKE_N" "$SMOKE_OPS" write "$w/truth.bin" || fail "smoke truth"
        for s in segments onegraph segments-recheck onegraph-recheck; do
            run "$SMOKE_N" "$SMOKE_OPS" write "$w/truth.bin" "$(arm_of "$s")" "$R" || fail "smoke $s"
        done
        uv run --no-project python -I "$C/kit-sqlmem/summarize.py" --smoke "$SMOKE_OPS" "$R" | tee -a "$R/console.txt" || fail smoke
        rm -rf "$w" ;;
    summary)
        compgen -G "$DKMEM_KIT/results/*/result.jsonl" > /dev/null || fail "no DiskANN3 results under $DKMEM_KIT" 4
        uv run --no-project python -I "$C/kit-sqlmem/summarize.py" "$HERE"/results/*-segments "$HERE"/results/*-onegraph "$HERE"/results/*-recheck \
            "$DKMEM_KIT"/results/*-commit "$DKMEM_KIT"/results/*-background > "$R/table.md" || fail summary
        cat "$R/table.md" ;;
    *)
        IFS=- read -r size mix setting <<< "$OUT"
        t="$WORK/$(truth_name "$size" "$mix")"; [ -s "$t" ] || fail "no truth: run OUT=truth-$size-$mix" 4
        [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || fail "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
        [ "${HUMEM_HOST_CPU:-}" = 4 ] || fail "a quota of ${HUMEM_HOST_CPU:-no} cores, the run takes 4" 5
        export DK_CACHE_MIB; DK_CACHE_MIB="$(field "$size" 5)"
        w="$WORK/run/$OUT"; rm -rf "$w"; mkdir -p "$w"; : > "$R/result.jsonl"; : > "$R/open.json"
        run "$(field "$size" 2)" "$(ops_of "$size" "$mix")" "$mix" "$t" "$(arm_of "$setting")" "$R" || { rm -rf "$w"; fail "$OUT"; }
        ls -l "$w" >> "$R/console.txt"; rm -rf "$w"
        [ "$(wc -l < "$R/result.jsonl")" = 1 ] || fail "no result row"
        uv run --no-project python -I "$C/kit-sqlmem/summarize.py" "$R" | tee -a "$R/console.txt" ;;
esac
echo "FINAL PASS $OUT" | tee -a "$R/console.txt"
