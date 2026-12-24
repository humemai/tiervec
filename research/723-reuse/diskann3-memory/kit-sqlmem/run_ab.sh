#!/usr/bin/env bash
# The update test of humemai/tiervec#723: DiskANN3 (arm dkm) and tiervec's own SQLite adapter (arms tv-*, src/tv.rs) over the same table,
# from one commit and one program. The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
#   build                   clone at the pin and build the program (untimed)
#   smoke                   the write mix at 20,000 rows for the five arms: every operation done, no deleted row returned, new rows found,
#                           rows scored at every checkpoint, for tiervec at least one seal and one merge, the open time after a close (untimed)
#   truth-<size>-write      the exact answers of the stream (untimed)
#   <size>-write-<arm>-r<i> one run: load, choice of the effort, the stream at 200 operations per second, then the open time of the database
#                           it leaves; with a quota of 4 cores (timed). size 100k 1m, i 1 2 3,
#                           arm dkm tv-seg tv-one tv-seg-rc tv-one-rc
#   summary                 one table per size of every run of this kit
# Results: results/$OUT/{result.jsonl, open.json, host.json, console.txt, env.txt}. host.json: what else used the host during a timed run.
# Exit: 0 ran (the table says whether the limits are met), 2 usage or SHA256SUMS, 3 the program failed, 4 precondition, 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
[[ "$KIT_SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "KIT_SHA is not a commit: make the kit with make_kit.sh" >&2; exit 2; }
ARMS=(dkm tv-seg tv-one tv-seg-rc tv-one-rc)
RUN='^(100k|1m)-write-(dkm|tv-seg|tv-one|tv-seg-rc|tv-one-rc)-r([123])$'
[[ "$OUT" =~ ^(build|smoke|summary|truth-(100k|1m)-write)$ || "$OUT" =~ $RUN ]] || { echo "unknown OUT $OUT" >&2; exit 2; }
R="$HERE/results/$OUT"; mkdir -p "$R" "$WORK/tmp"
export TMPDIR="$WORK/tmp" CARGO_BUILD_JOBS=4
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
{ date -Is; hostname; echo "label $OUT sha $KIT_SHA cpus $allowed"; cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; } >> "$R/env.txt"
SRC="$WORK/tiervec"; C="$SRC/research/723-reuse/diskann3-memory"; BIN="$C/target/release/diskann3-memory-proto"
fail() { echo "FINAL FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-3}"; }
if [ "$OUT" = build ]; then
    [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC"
    git -C "$SRC" fetch -q origin
    git -C "$SRC" cat-file -e "$KIT_SHA^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$KIT_SHA"
    git -C "$SRC" checkout -q --detach "$KIT_SHA"
    [ -z "$(git -C "$SRC" status --porcelain --untracked-files=no)" ] || fail "edited files in $SRC: the build would not be the pin" 4
    # from the crate's folder: its rust-toolchain.toml names the compiler
    (cd "$C" && CARGO_TARGET_DIR="$C/target" KIT_PIN="$KIT_SHA" cargo build --release --locked) > "$R/build.log" 2>&1 || { tail -n 30 "$R/build.log"; fail build; }
    echo "$KIT_SHA" > "$WORK/BUILT"; echo "FINAL PASS build" | tee -a "$R/console.txt"; exit 0
fi
[ "$(cat "$WORK/BUILT" 2> /dev/null)" = "$KIT_SHA" ] || fail "not built at $KIT_SHA: run OUT=build" 4
export KIT_PIN_EXPECT="$KIT_SHA"
[ -s "$POOL" ] && [ -s "$QUERIES" ] || fail "pool or queries missing: $POOL $QUERIES" 4
# settings.tsv: size, rows, operations, SQLite page cache in MiB
field() { awk -F'\t' -v s="$1" -v f="$2" '$1==s{print $f}' settings.tsv; }
truth_name() { echo "truth-write-$(field "$1" 2)-$(field "$1" 3).bin"; }
gen() { # n ops out
    "$BIN" gen --metric "$METRIC" --pool "$POOL" --queries "$QUERIES" --n "$1" --ops "$2" --mix write --seed 1 --out "$3" >> "$R/console.txt" 2>&1
}
# the program's arm of an arm of this kit
kind_of() {
    case "$1" in
        dkm) echo dkm ;;
        tv-seg) echo tv-segments ;;
        tv-one) echo tv-onegraph-t5000 ;;
        tv-seg-rc) echo tv-segments-recheck ;;
        tv-one-rc) echo tv-onegraph-t5000-recheck ;;
        *) return 1 ;;
    esac
}
run() { # n ops truth arm outdir; the database stays in $w until the open time is read
    local kind; kind="$(kind_of "$4")"
    # the settings of dkm come from the environment: the defaults of the program, but for these
    local with=(env -u DKM_RERANK -u DKM_SIGMAS DKM_APPLY=background DKM_THREADS="$BUILD_THREADS")
    "${with[@]}" "$BIN" stream --metric "$METRIC" --arm "$kind" --n "$1" --ops "$2" --mix write --rate 200 --target "$TARGET" --pool "$POOL" \
        --queries "$QUERIES" --truth "$3" --work "$w" --out "$5/result.jsonl" >> "$R/console.txt" 2>&1 &&
        "${with[@]}" "$BIN" opentime --arm "$kind" --metric "$METRIC" --db "$w/$kind-write-$1-r1.db" 2>> "$R/console.txt" >> "$5/open.json"
}
# busy CPU time of the host, CPU time of this job's own control group, microseconds in which every task that ran waited for a disk
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
snap() {
    echo "$(date +%s.%N) $(awk '/^cpu /{print $2+$3+$4+$7+$8+$9}' /proc/stat) $(awk '$1=="usage_usec"{print $2}' "$cg/cpu.stat") $(sed -n 's/^full.*total=//p' /proc/pressure/io)"
}
host_json() { # snapshot before, snapshot after
    awk -v a="$1" -v b="$2" -v hz="$(getconf CLK_TCK)" 'BEGIN{split(a,x," "); split(b,y," "); t=y[1]-x[1]; if(t<=0)t=1; o=((y[2]-x[2])/hz-(y[3]-x[3])/1e6)/t
        printf "{\"seconds\":%.0f,\"other_cores\":%.2f,\"disk_stall\":%.4f}\n", t, o<0?0:o, (y[4]-x[4])/1e6/t}'
}
case "$OUT" in
    truth-*)
        size="${OUT#truth-}"; size="${size%-write}"; t="$WORK/$(truth_name "$size")"
        gen "$(field "$size" 2)" "$(field "$size" 3)" "$t.tmp" || fail truth
        mv "$t.tmp" "$t"
        sha256sum "$t" | tee -a "$R/console.txt" ;;
    smoke)
        w="$WORK/run/smoke"; rm -rf "$w"; mkdir -p "$w"
        export DK_CACHE_MIB; DK_CACHE_MIB="$(field 100k 4)"
        gen "$SMOKE_N" "$SMOKE_OPS" "$w/truth.bin" || fail "smoke truth"
        dirs=()
        for a in "${ARMS[@]}"; do
            d="$R/$a"; mkdir -p "$d"; : > "$d/result.jsonl"; : > "$d/open.json"
            run "$SMOKE_N" "$SMOKE_OPS" "$w/truth.bin" "$a" "$d" || fail "smoke $a"
            dirs+=("$d")
        done
        uv run --no-project python -I "$C/kit-sqlmem/summarize.py" --smoke "$SMOKE_OPS" "${dirs[@]}" > "$R/table.md" || { cat "$R/table.md"; fail smoke; }
        cat "$R/table.md" | tee -a "$R/console.txt"
        rm -rf "$w" ;;
    summary)
        dirs=()
        for d in "$HERE"/results/*-write-*-r[123]; do [ -d "$d" ] && dirs+=("$d"); done
        [ "${#dirs[@]}" -gt 0 ] || fail "no runs under results/" 4
        uv run --no-project python -I "$C/kit-sqlmem/summarize.py" "${dirs[@]}" > "$R/table.md" || { cat "$R/table.md"; fail summary; }
        cat "$R/table.md" ;;
    *)
        [[ "$OUT" =~ $RUN ]]
        size="${BASH_REMATCH[1]}"; arm="${BASH_REMATCH[2]}"
        t="$WORK/$(truth_name "$size")"; [ -s "$t" ] || fail "no truth: run OUT=truth-$size-write" 4
        [ "${HUMEM_HOST_CPU:-}" = 4 ] || fail "a quota of ${HUMEM_HOST_CPU:-no} cores, the run takes 4" 5
        [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || fail "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
        export DK_CACHE_MIB; DK_CACHE_MIB="$(field "$size" 4)"
        w="$WORK/run/$OUT"; rm -rf "$w"; mkdir -p "$w"; : > "$R/result.jsonl"; : > "$R/open.json"
        before="$(snap)"
        run "$(field "$size" 2)" "$(field "$size" 3)" "$t" "$arm" "$R" || { rm -rf "$w"; fail "$OUT"; }
        host_json "$before" "$(snap)" > "$R/host.json"
        ls -l "$w" >> "$R/console.txt"; rm -rf "$w"
        [ "$(wc -l < "$R/result.jsonl")" = 1 ] || fail "no result row"
        uv run --no-project python -I "$C/kit-sqlmem/summarize.py" "$R" | tee -a "$R/console.txt" ;;
esac
echo "FINAL PASS $OUT" | tee -a "$R/console.txt"
