#!/usr/bin/env bash
# Filtered search inside SQLite without writes (humemai/tiervec#723): src/filter.rs. The Worker starts it as `bash ./run_ab.sh` with
# OUT=<label>.
#   build              clone at the pin and build the program (untimed)
#   smoke              truth, the four databases, and every case at 20,000 rows, checked (untimed)
#   truth              the filter columns and the exact filtered answers (untimed)
#   db-<engine>        the one database of an engine, used by all of its cases; its build time, size and peak memory (untimed by the
#                      results, but give it 4 cores as a run)
#   run-<engine>-r<i>  every case on that database, one search thread, a quota of 4 cores (timed). engine exact tiervec vec1-flat vec1-ivf
#   summary            one table of every run
# DiskANN3 (engine dkm) has no filtered search in this program yet.
# Exit: 0 ran, 2 usage or SHA256SUMS, 3 the program failed, 4 precondition, 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
[[ "$KIT_SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "KIT_SHA is not a commit: make the kit with make_kit.sh" >&2; exit 2; }
ENGINES=(exact tiervec vec1-flat vec1-ivf)
DB='^db-(exact|tiervec|vec1-flat|vec1-ivf)$'
RUN='^run-(exact|tiervec|vec1-flat|vec1-ivf)-r([123])$'
[[ "$OUT" =~ ^(build|smoke|truth|summary)$ || "$OUT" =~ $DB || "$OUT" =~ $RUN ]] || { echo "unknown OUT $OUT" >&2; exit 2; }
R="$HERE/results/$OUT"; mkdir -p "$R" "$WORK/tmp"
export TMPDIR="$WORK/tmp" CARGO_BUILD_JOBS=4 DK_CACHE_MIB="$CACHE_MIB"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
{ date -Is; hostname; echo "label $OUT sha $KIT_SHA cpus $allowed"; cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; df -h "$WORK"; } >> "$R/env.txt"
SRC="$WORK/tiervec"; C="$SRC/research/723-reuse/diskann3-memory"; BIN="$C/target/release/diskann3-memory-proto"
fail() { echo "FINAL FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-3}"; }
if [ "$OUT" = build ]; then
    [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC"
    git -C "$SRC" fetch -q origin
    git -C "$SRC" cat-file -e "$KIT_SHA^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$KIT_SHA"
    git -C "$SRC" checkout -q --detach "$KIT_SHA"
    [ -z "$(git -C "$SRC" status --porcelain --untracked-files=no)" ] || fail "edited files in $SRC: the build would not be the pin" 4
    (cd "$C" && CARGO_TARGET_DIR="$C/target" KIT_PIN="$KIT_SHA" cargo build --release --locked) > "$R/build.log" 2>&1 || { tail -n 30 "$R/build.log"; fail build; }
    echo "$KIT_SHA" > "$WORK/BUILT"; echo "FINAL PASS build" | tee -a "$R/console.txt"; exit 0
fi
[ "$(cat "$WORK/BUILT" 2> /dev/null)" = "$KIT_SHA" ] || fail "not built at $KIT_SHA: run OUT=build" 4
export KIT_PIN_EXPECT="$KIT_SHA"
[ -s "$POOL" ] && [ -s "$QUERIES" ] || fail "pool or queries missing: $POOL $QUERIES" 4
# a marker holds the pin and is there only after its step succeeded: a file that a failed step or another kit left does not count
done_at_pin() { [ "$(cat "$1" 2> /dev/null)" = "$KIT_SHA" ]; }
truth() { # n dir; a new truth makes every database of the folder stale
    rm -f "$2"/*.ok &&
        "$BIN" filtertruth --pool "$POOL" --queries "$QUERIES" --n "$1" --dir "$2" 2>> "$R/console.txt" &&
        echo "$KIT_SHA" > "$2/truth.ok"
}
db() { # engine n dir outdir
    rm -f "$3/$1.ok" &&
        "$BIN" filterdb --engine "$1" --pool "$POOL" --n "$2" --dir "$3" --db "$3/$1.db" 2>> "$R/console.txt" > "$4/db.json" &&
        echo "$KIT_SHA" > "$3/$1.ok"
}
search() { # engine n dir outdir; results.jsonl is there only for a run that ended well
    rm -f "$4/results.jsonl" "$4/results.jsonl.tmp" &&
        "$BIN" filterrun --engine "$1" --db "$3/$1.db" --dir "$3" --queries "$QUERIES" --n "$2" --out "$4/results.jsonl.tmp" >> "$R/console.txt" 2>&1 &&
        mv "$4/results.jsonl.tmp" "$4/results.jsonl"
}
table() { uv run --no-project python -I "$C/kit-sqlfilter/summarize.py" "$@" > "$R/table.md" || { cat "$R/table.md"; fail table; }; cat "$R/table.md" | tee -a "$R/console.txt"; }
D="$WORK/data-$N"
case "$OUT" in
    smoke)
        w="$WORK/smoke"; rm -rf "$w"; mkdir -p "$w"
        truth "$SMOKE_N" "$w" || fail "smoke truth"
        dirs=()
        for e in "${ENGINES[@]}"; do
            mkdir -p "$R/$e"
            db "$e" "$SMOKE_N" "$w" "$R/$e" || fail "smoke db $e"
            search "$e" "$SMOKE_N" "$w" "$R/$e" || fail "smoke run $e"
            dirs+=("$R/$e")
        done
        table --smoke "${dirs[@]}"
        rm -rf "$w" ;;
    truth)
        mkdir -p "$D"
        truth "$N" "$D" || fail truth
        sha256sum "$D/c.bin" "$D/groups.tsv" | tee -a "$R/console.txt" ;;
    summary)
        dirs=(); incomplete=()
        for d in "$HERE"/results/run-*-r[123]; do
            if [ -s "$d/results.jsonl" ]; then dirs+=("$d"); elif [ -d "$d" ]; then incomplete+=("${d##*/}"); fi
        done
        [ "${#dirs[@]}" -gt 0 ] || fail "no finished runs under results/" 4
        table "${dirs[@]}"
        for d in "${incomplete[@]}"; do echo "incomplete, left out: $d" | tee -a "$R/table.md"; done
        cat "$HERE"/results/db-*/db.json | tee -a "$R/table.md" ;;
    db-*)
        done_at_pin "$D/truth.ok" || fail "no truth at this pin: run OUT=truth" 4
        db "${OUT#db-}" "$N" "$D" "$R" || fail "$OUT"
        cat "$R/db.json" | tee -a "$R/console.txt" ;;
    run-*)
        [[ "$OUT" =~ $RUN ]]
        engine="${BASH_REMATCH[1]}"
        rm -f "$R/results.jsonl"
        done_at_pin "$D/truth.ok" || fail "no truth at this pin: run OUT=truth" 4
        done_at_pin "$D/$engine.ok" || fail "no finished database at this pin: run OUT=db-$engine" 4
        [ "${HUMEM_HOST_CPU:-}" = 4 ] || fail "a quota of ${HUMEM_HOST_CPU:-no} cores, the run takes 4" 5
        [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || fail "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
        search "$engine" "$N" "$D" "$R" || fail "$OUT"
        table "$R" ;;
esac
echo "FINAL PASS $OUT" | tee -a "$R/console.txt"
