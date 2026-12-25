#!/usr/bin/env bash
# The fair round of humemai/tiervec#752 on the mini, three runs at a time. The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
#   truth            the exact answers of the 1,000,000-vector stream, written under another name first (untimed)
#   smoke            every picked setting at 20,000 vectors, 2,000 operations: a row exists and no deleted row came back (untimed)
#   <library>-r<N>   run N (1 to 5) of the picked setting of a library (timed), in any order: the queue sets the order and who runs beside whom
#   summary          the table of every counted run, and what else ran beside each
# Nothing is built here: the driver and the adapters are those that the step build of fair-752-1m-mini-20261224 made, read in its work folder.
# Each run may use 2 cores (a quota on the host's performance cores, no core of its own). Nothing is refused for other programs: load.tsv keeps
# what ran beside it, and env.txt how long the quota held the run back.
# A label that has a counted run (RAN) is never run again.
# Results: results/$OUT/{result.jsonl, console.txt, env.txt, load.tsv, RAN}. Exit: 0 ran (the row says whether the limits are met), 2 usage or
# SHA256SUMS, 3 the program failed, 4 precondition (run it again), 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "bad label $OUT" >&2; exit 2; }
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
R="$HERE/results/$OUT"; mkdir -p "$R"
refuse() { echo "FINAL FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-4}"; }
fail() { refuse "$1" "${2:-3}"; }
mkdir -p "$WORK/tmp"
case "$(stat -f -c %T "$WORK")" in tmpfs | ramfs) refuse "WORK is in memory ($WORK): its files would count as memory of the runs" ;; esac
export TMPDIR="$WORK/tmp" CARGO_BUILD_JOBS=4 JOBS=4
THIRD="$WORK/third"
export FAISS_ROOT="$THIRD/faiss" VSAG_ROOT="$THIRD/vsag" RABITQ_ROOT="$THIRD/rabitq"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
[ ! -f "$R/env.txt" ] || cat "$R/env.txt" >> "$R/attempts.log"
{ date -Is; hostname; echo "label $OUT sha $TIERVEC_SHA quota ${HUMEM_HOST_CPU:-none} cpus $allowed"; echo "cpu.max $(cat "$cg/cpu.max" 2> /dev/null || echo unknown)"
  cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; } > "$R/env.txt"
SRC="$WORK/tiervec"; B="$SRC/research/752-core-bakeoff"; D="$B/target/release/bakeoff"
LIBRARIES="tiervec faiss qdrant diskann3 vsag rabitq"
so_of() { case "$1" in
    tiervec | qdrant | diskann3) echo "$B/adapters/$1/target/release/libbk_$1.so" ;;
    faiss | vsag | rabitq) echo "$B/adapters/$1/build/libbk_$1.so" ;;
    *) return 1 ;; esac; }
TRUTH="$WORK/truth-write-$N-$OPS-s$SEED.bin"  # the seed is in the name: another stream's answers cannot be read by mistake

# --- the load of other programs: busy CPU time of the host minus the CPU time of this job's own control group ---
busy() { awk '/^cpu /{print $2+$3+$4+$7+$8+$9}' /proc/stat; }
own() { awk '$1=="usage_usec"{print $2}' "$cg/cpu.stat"; }
snap() { echo "$(date +%s.%N) $(busy) $(own)"; }
other_cores() { # snapshot before, snapshot after
    awk -v a="$1" -v b="$2" -v hz="$(getconf CLK_TCK)" 'BEGIN{split(a,x," "); split(b,y," "); t=y[1]-x[1]; if(t<=0)t=1; o=((y[2]-x[2])/hz-(y[3]-x[3])/1e6)/t; printf "%.2f\n", o<0?0:o}'
}
watch_load() { # one line a minute, and one for the rest at the end when it is 20 seconds or more: seconds, other cores, loadavg
    local a b s start; a="$(snap)"; start="${a%%.*}"
    window() { b="$(snap)"; s=$((${b%%.*} - start)); echo -e "$s\t$(other_cores "$a" "$b")\t$(cut -d' ' -f1-3 /proc/loadavg)"; a="$b"; }
    trap 'kill "${nap:-}" 2> /dev/null || true; b="$(snap)"; [ $((${b%%.*} - ${a%%.*})) -lt 20 ] || window; exit 0' TERM
    while :; do sleep 60 & nap=$!; wait "$nap"; window; done
}

[ "$(cat "$WORK/BUILT" 2> /dev/null)" = "$TIERVEC_SHA" ] || refuse "the final's work folder is not built at $TIERVEC_SHA"
cmp -s picked.tsv "$FINAL_KIT/picked.tsv" || refuse "picked.tsv differs from $FINAL_KIT/picked.tsv"

one() { # table name n ops truth out extra... : one run of the row `name` of a settings table
    local table="$1" s="$2" n="$3" ops="$4" t="$5" o="$6" lib params w rc=0; shift 6
    lib="$(awk -F'\t' -v s="$s" '$1==s{print $2}' "$table")"; params="$(awk -F'\t' -v s="$s" '$1==s{print $3}' "$table")"
    [ -n "$lib" ] || { echo "no setting $s in $table" >&2; return 2; }
    w="$WORK/run/b-$OUT-$s"; rm -rf "$w"; mkdir -p "$w"
    TMPDIR="$w" "$D" run --adapter "$(so_of "$lib")" --pool "$POOL" --queries "$QUERIES" --truth "$t" --n "$n" --ops "$ops" --seed "$SEED" --mix write --metric cos \
        --threads "$THREADS" --effort-grid "$EFFORT_GRID" --label "${LABEL:-$s}" --params "$params" --work "$w" --out "$o" "$@" >> "$R/console.txt" 2>&1 || rc=3
    rm -rf "$w"; return "$rc"
}

timed() { # table name : one counted run, with the load of other programs beside it
    local table="$1" s="$2" a b q before mean spike mon rc=0
    [ ! -f "$R/RAN" ] || refuse "$OUT has a counted run already"
    [ -s "$TRUTH" ] || refuse "no truth file $TRUTH"
    [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || refuse "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
    q="${HUMEM_HOST_CPU:-}"; [ "${q%.0}" = "$CLAIM_CPU" ] || refuse "the claim must be $CLAIM_CPU cpu, is ${HUMEM_HOST_CPU:-none}" 5
    exec 9> "$R/lock"; flock -n 9 || refuse "$OUT is running already"
    sha256sum "$D" "$(so_of "$s")" >> "$R/env.txt"
    a="$(snap)"; sleep "$QUIET_SECONDS"; before="$(other_cores "$a" "$(snap)")"
    echo "other cores before $before, loadavg $(cat /proc/loadavg)" >> "$R/env.txt"
    : > "$R/result.jsonl"
    watch_load > "$R/load.tsv" 9>&- & mon=$!
    held() { echo "quota $1: $(grep -E '^(nr_periods|nr_throttled|throttled_usec) ' "$cg/cpu.stat" 2> /dev/null | tr '\n' ' ')" >> "$R/env.txt"; }
    held "before the run"; a="$(snap)"; LABEL="$OUT" one "$table" "$s" "$N" "$OPS" "$TRUTH" "$R/result.jsonl" --cpus "$allowed" 9>&- || rc=$?
    b="$(snap)"; held "after the run"; kill "$mon" 2> /dev/null || true; wait "$mon" 2> /dev/null || true
    mean="$(other_cores "$a" "$b")"; spike="$(cut -f2 "$R/load.tsv" | sort -g | tail -n 1)"
    echo "other cores during the run: mean $mean, largest minute ${spike:-none}, loadavg after $(cat /proc/loadavg)" >> "$R/env.txt"
    if [ "$rc" != 0 ] || [ "$(wc -l < "$R/result.jsonl")" != 1 ]; then echo "program failed" > "$R/RAN"; fail "$s: no result row (exit $rc)"; fi
    ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || { echo "a deleted row came back" > "$R/RAN"; fail "a deleted row came back"; }
    echo "result" > "$R/RAN"
    uv run --no-project python -I "$B/summarize.py" "$R/result.jsonl" | tee -a "$R/console.txt"
}

case "$OUT" in
    truth)
        "$D" gen --pool "$POOL" --queries "$QUERIES" --n "$N" --ops "$OPS" --mix write --metric cos --seed "$SEED" --out "$TRUTH.b-tmp" >> "$R/console.txt" 2>&1 && mv "$TRUTH.b-tmp" "$TRUTH" || fail truth ;;
    smoke)
        rm -f "$R/PASS"; : > "$R/result.jsonl"; t="$WORK/tmp/truth-smoke-b.bin"
        "$D" gen --pool "$POOL" --queries "$QUERIES" --n 20000 --ops 2000 --mix write --metric cos --seed "$SEED" --out "$t" >> "$R/console.txt" 2>&1 || fail truth
        for s in $LIBRARIES; do one picked.tsv "$s" 20000 2000 "$t" "$R/result.jsonl" || fail "smoke $s"; done
        got=$(wc -l < "$R/result.jsonl"); [ "$got" = 6 ] || fail "smoke has $got rows of 6"
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || fail "a deleted row came back" ;;
    summary)
        shopt -s nullglob; good=()
        for f in "$HERE"/results/*-r[1-5]/result.jsonl; do [ "$(cat "${f%/result.jsonl}/RAN" 2> /dev/null)" != result ] || good+=("$f"); done
        [ "${#good[@]}" -gt 0 ] || refuse "no counted run to summarize"
        uv run --no-project python -I "$B/summarize.py" "${good[@]}" > "$R/runs.md" || fail summary
        {   cat "$R/runs.md"
            printf '\n| label | run |\n|---|---|\n'
            for l in $LIBRARIES; do for n in 1 2 3 4 5; do
                d="$HERE/results/$l-r$n"; [ "$n" = 1 ] || [ -d "$d" ] || continue
                s="$(cat "$d/RAN" 2> /dev/null || true)"
                if [ -z "$s" ]; then s="NOT COUNTED (not run, still running, or stopped)"; elif [ "$s" != result ]; then s="FAILED: $s"; fi
                echo "| $l-r$n | $s |"
            done; done
            printf '\n| run | cores used by other programs, largest minute |\n|---|---|\n'
            for f in "${good[@]}"; do d="${f%/result.jsonl}"; echo "| ${d##*/} | $(cut -f2 "$d/load.tsv" | sort -g | tail -n 1) |"; done
        } > "$R/table.md" || fail summary
        cat "$R/table.md" ;;
    *-r[1-5])
        s="${OUT%-r[1-5]}"; case " $LIBRARIES " in *" $s "*) ;; *) refuse "unknown label $OUT" 2 ;; esac
        [ -f "$HERE/results/smoke/PASS" ] || refuse "run OUT=smoke first: it has not passed"
        timed picked.tsv "$s" ;;
    *) echo "unknown OUT $OUT" >&2; exit 2 ;;
esac
[ "$OUT" != smoke ] || : > "$R/PASS"
echo "FINAL PASS $OUT" | tee -a "$R/console.txt"
