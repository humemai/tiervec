#!/usr/bin/env bash
# Four questions of a host database about vector engines inside SQLite (humemai/tiervec#723): DiskANN3 (arm dkm), tiervec's own adapter
# (tv-segments, tv-onegraph-t5000, codes only), and vec1's flat scan. The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
#   build     clone at the pin and build the program (untimed)
#   smoke     every step at 20,000 vectors; fails when a row of the tables has no numbers (untimed)
#   100k, 1m  every step at that size (timed): load, open to first result (20 cold and 20 warm processes each), at 100k the backlog
#             levels, the write lock under the stream, the interrupts, and fork()
#   summary   the tables of every label of this kit that ran
# Results: results/$OUT/{load,check,probe,writes,interrupt}.jsonl, table.md, console.txt, env.txt.
# Exit: 0 ran, 2 usage or SHA256SUMS, 3 the program or the table failed, 4 precondition, 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
[[ "$KIT_SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "KIT_SHA is not a commit: make the kit with make_kit.sh" >&2; exit 2; }
[[ "$OUT" =~ ^(build|smoke|100k|1m|summary)$ ]] || { echo "unknown OUT $OUT" >&2; exit 2; }
R="$HERE/results/$OUT"; mkdir -p "$R" "$WORK/tmp"
export TMPDIR="$WORK/tmp" CARGO_BUILD_JOBS=4
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
{ date -Is; hostname; echo "label $OUT sha $KIT_SHA cpus $allowed"; cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; df -h "$WORK" | tail -n 1; } >> "$R/env.txt"
SRC="$WORK/tiervec"; C="$SRC/research/723-reuse/host-needs"; BIN="$C/target/release/host-needs"
fail() { echo "FINAL FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-3}"; }
if [ "$OUT" = build ]; then
    [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC"
    git -C "$SRC" fetch -q origin
    git -C "$SRC" cat-file -e "$KIT_SHA^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$KIT_SHA"
    git -C "$SRC" checkout -q --detach "$KIT_SHA"
    [ -z "$(git -C "$SRC" status --porcelain --untracked-files=no)" ] || fail "edited files in $SRC: the build would not be the pin" 4
    # from the crate's folder: its rust-toolchain.toml names the compiler
    (cd "$C" && CARGO_TARGET_DIR="$C/target" cargo build --release --locked) > "$R/build.log" 2>&1 || { tail -n 30 "$R/build.log"; fail build; }
    echo "$KIT_SHA" > "$WORK/BUILT"; echo "FINAL PASS build" | tee -a "$R/console.txt"; exit 0
fi
[ "$(cat "$WORK/BUILT" 2> /dev/null)" = "$KIT_SHA" ] || fail "not built at $KIT_SHA: run OUT=build" 4
summarize() { uv run --no-project python -I "$C/kit/summarize.py" "$@"; }
if [ "$OUT" = summary ]; then
    dirs=()
    for d in "$HERE"/results/100k "$HERE"/results/1m; do [ -d "$d" ] && dirs+=("$d"); done
    [ "${#dirs[@]}" -gt 0 ] || fail "no runs under results/" 4
    summarize "${dirs[@]}" > "$R/table.md" || { cat "$R/table.md"; fail summary; }
    cat "$R/table.md"; echo "FINAL PASS summary" | tee -a "$R/console.txt"; exit 0
fi
[ -s "$POOL" ] && [ -s "$QUERIES" ] || fail "pool or queries missing: $POOL $QUERIES" 4

# settings.tsv: size, rows, operations of the stream, cold processes, warm processes
field() { awk -F'\t' -v s="$1" -v f="$2" '$1==s{print $f}' settings.tsv; }
if [ "$OUT" = smoke ]; then
    N="$SMOKE_N"; OPS="$SMOKE_OPS"; REPS="$SMOKE_REPS"; WARM="$SMOKE_REPS"
else
    N="$(field "$OUT" 2)"; OPS="$(field "$OUT" 3)"; REPS="$(field "$OUT" 4)"; WARM="$(field "$OUT" 5)"
    [ "${HUMEM_HOST_CPU:-}" = 4 ] || fail "a quota of ${HUMEM_HOST_CPU:-no} cores, the run takes 4" 5
    [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || fail "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
fi
ARMS=(dkm tv-segments tv-onegraph-t5000 vec1)
W="$WORK/run/$OUT"; rm -rf "$W"; mkdir -p "$W"
rm -f "$R"/{load,check,probe,writes,interrupt}.jsonl
data=(--pool "$POOL" --queries "$QUERIES")
hn() { "$BIN" "$@" >> "$R/console.txt" 2>&1; }
reps() { # state-dir q state [more]
    local dir="$1" q="$2" state="$3"; shift 3
    hn reps --dir "$dir" "${data[@]}" --q "$q" --state "$state" --out "$R/probe.jsonl" "$@" || fail "probe $q $state $dir"
}
check() { hn check --dir "$1" "${data[@]}" --state "$2" --out "$R/check.jsonl" || fail "check $2 $1"; }

for a in "${ARMS[@]}"; do
    hn load --arm "$a" --n "$N" --dir "$W/$a/fresh" "${data[@]}" --out "$R/load.jsonl" || fail "load $a"
    # 1 percent of the rows changed after the last snapshot or seal
    hn backlog --from "$W/$a/fresh" --dir "$W/$a/pct" "${data[@]}" --stream "$((N / 100))" || fail "backlog $a"
    for st in fresh pct; do
        check "$W/$a/$st" "$st"
        reps "$W/$a/$st" 1 "$st" --reps "$REPS" --warm "$WARM"
    done
done

# programs that write a few rows, search once, and leave, with a backlog that nobody merges (100k and the smoke)
if [ "$N" -le 100000 ]; then
    for level in 0 1 5 20 100; do
        new=$((N * level / 100))
        for a in "${ARMS[@]}"; do
            d="$W/$a/new"
            hn backlog --from "$W/$a/fresh" --dir "$d" "${data[@]}" --new "$new" || fail "backlog $a $new"
            check "$d" "new-$new"
            warm="$WARM"
            # dkm replays the whole backlog at every open: at large levels a process takes seconds, so fewer warm ones
            [ "$a" = dkm ] && [ "$level" -ge 20 ] && [ "$warm" -gt 3 ] && warm=3
            if [ "$a" = dkm ]; then
                cp -r "$d" "$d-close"
                reps "$d-close" close "new-$new" --write 1 --end drop --reps 0 --warm 1
                rm -rf "$d-close"
            fi
            reps "$d" 3 "new-$new" --write 1 --end exit --reps "$REPS" --warm "$warm"
            rm -rf "$d"
        done
    done
fi

for a in "${ARMS[@]}"; do
    # vec1 has no maintenance of its own; at 1m its scans cannot keep up with the stream
    [ "$a" = vec1 ] && [ "$N" -gt 100000 ] && continue
    hn writes --from "$W/$a/fresh" --dir "$W/$a/work" --ops "$OPS" --rate 200 "${data[@]}" --out "$R/writes.jsonl" || fail "writes $a"
    rm -rf "$W/$a/work"
done

for a in "${ARMS[@]}"; do
    hn interrupt --dir "$W/$a/fresh" --search-dir "$W/$a/pct" --work "$W/$a/work" "${data[@]}" --out "$R/interrupt.jsonl" || fail "interrupt $a"
    rm -rf "$W/$a/work"
    hn fork --dir "$W/$a/fresh" --queries "$QUERIES" --out "$R/interrupt.jsonl" || fail "fork $a"
done
du -sh "$W"/* >> "$R/console.txt"
rm -rf "$W"
smoke=(); [ "$OUT" = smoke ] && smoke=(--smoke)
summarize "${smoke[@]}" "$R" > "$R/table.md" || { cat "$R/table.md"; fail "$OUT"; }
cat "$R/table.md"
echo "FINAL PASS $OUT" | tee -a "$R/console.txt"
