#!/usr/bin/env bash
# The fair round of humemai/tiervec#752 at 10,000,000 vectors. The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
#   pool             the 10,600,000-row pool file: build.sh, idle disk priority, at most WRITE_MB_S (untimed)
#   truth            the exact answers of the stream over that file (untimed, about 30 GB of memory)
#   smoke            every picked setting at SMOKE_N vectors: a row exists and no deleted row came back (untimed)
#   <library>-r<N>   run N (1 to 5) of the picked setting of a library (timed), in any order
#   summary          the table of every counted run, and what else ran beside each
# Nothing is built here: the driver and the adapters are those of fair-752-1m-20261224, read in BUILD_WORK. smoke records their sha256,
# and a timed run refuses other bytes. Before the driver loads an index it computes the tuning answers with a copy of all N rows in memory
# (N * 3072 bytes, 29 GiB): a lock in WORK lets one run at a time do that, so a second run waits before it starts its driver.
# Each run has 4 performance cores of its own and may share the host: nothing is refused for other programs, load.tsv keeps what ran beside it.
# A label that has a counted run (RAN) is never run again.
#   aging-*, <name>-aging-r<N>: the aging test, see aging.sh
# Results: results/$OUT/{result.jsonl, console.txt, env.txt, load.tsv, RAN}. Exit: 0 ran (the row says whether the limits are met), 2 usage or
# SHA256SUMS, 3 the program failed, 4 precondition (run it again), 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "bad label $OUT" >&2; exit 2; }
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a
# shellcheck source=/dev/null
. ./config.env
set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
R="$HERE/results/$OUT"; mkdir -p "$R"
refuse() { echo "FINAL FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-4}"; }
fail() { refuse "$1" "${2:-3}"; }
mkdir -p "$WORK/tmp"
case "$(stat -f -c %T "$WORK")" in tmpfs | ramfs) refuse "WORK is in memory ($WORK): its files would count as memory of the runs" ;; esac
export TMPDIR="$WORK/tmp" CARGO_BUILD_JOBS=4 JOBS=4
THIRD="$BUILD_WORK/third"
export FAISS_ROOT="$THIRD/faiss" VSAG_ROOT="$THIRD/vsag" RABITQ_ROOT="$THIRD/rabitq"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
[ ! -f "$R/env.txt" ] || cat "$R/env.txt" >> "$R/attempts.log"
{ date -Is; hostname; echo "label $OUT sha $TIERVEC_SHA quota ${HUMEM_HOST_CPU:-none} cpus $allowed"; echo "cpu.max $(cat "$cg/cpu.max" 2> /dev/null || echo unknown)"
  cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; df -B1 --output=avail,target "$WORK"; } > "$R/env.txt"
SRC="$BUILD_WORK/tiervec"; B="$SRC/research/752-core-bakeoff"; D="$B/target/release/bakeoff"
LIBRARIES="tiervec faiss qdrant diskann3 vsag rabitq"
so_of() { case "$1" in
    tiervec | qdrant | diskann3) echo "$B/adapters/$1/target/release/libbk_$1.so" ;;
    faiss | vsag | rabitq) echo "$B/adapters/$1/build/libbk_$1.so" ;;
    *) return 1 ;; esac; }
POOL="$WORK/pool-$((ORIG_ROWS + EXTRA_ROWS)).bin"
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

# the aging test has its own driver and candidates (aging.sh): nothing below is its concern
case "$OUT" in
    aging-* | *-aging-r[1-3])
        # shellcheck source=aging.sh
        . ./aging.sh
        echo "FINAL PASS $OUT" | tee -a "$R/console.txt"; exit 0 ;;
esac

[ "$(cat "$BUILD_WORK/BUILT" 2> /dev/null)" = "$TIERVEC_SHA" ] || refuse "$BUILD_WORK is not built at $TIERVEC_SHA"
cmp -s picked.tsv "$FINAL_KIT/results/pick/picked.tsv" || refuse "picked.tsv differs from $FINAL_KIT/results/pick/picked.tsv"
programs() { local l files=("$D"); for l in $LIBRARIES; do files+=("$(so_of "$l")"); done; sha256sum "${files[@]}"; }

# The driver's RssAnon passes N*3072 bytes while it computes the tuning answers and falls again before the build: then the lock is free.
release_after_answers() { # pid
    local kib high=0
    ANSWERED=0
    while kill -0 "$1" 2> /dev/null; do
        kib="$(awk '/^RssAnon:/{print $2}' "/proc/$1/status" 2> /dev/null || true)"
        [ "${kib:-0}" -lt $((N * 3 / 2)) ] || high=1
        [ -n "$kib" ] || break  # it has exited
        if [ "$high" = 1 ] && [ "$kib" -lt $((N * 3 / 4)) ]; then ANSWERED=1; break; fi
        sleep 2
    done
    flock -u 8
}

DRIVER=""
trap '[ -z "$DRIVER" ] || kill "$DRIVER" 2> /dev/null || true' EXIT
trap 'exit 143' INT TERM
lock_answers() { exec 8> "$WORK/answers.lock"; echo "$(date -Is) waiting for the answers lock" >> "$R/env.txt"; flock 8; echo "$(date -Is) has it" >> "$R/env.txt"; }

one() { # table name n ops truth out extra... : one run of the row `name` of a settings table
    local table="$1" s="$2" n="$3" ops="$4" t="$5" o="$6" lib params w pid rc=0; shift 6
    lib="$(awk -F'\t' -v s="$s" '$1==s{print $2}' "$table")"; params="$(awk -F'\t' -v s="$s" '$1==s{print $3}' "$table")"
    [ -n "$lib" ] || { echo "no setting $s in $table" >&2; return 2; }
    w="$WORK/run/$OUT-$s"; rm -rf "$w"; mkdir -p "$w"
    TMPDIR="$w" "$D" run --adapter "$(so_of "$lib")" --pool "$POOL" --queries "$QUERIES" --truth "$t" --n "$n" --ops "$ops" --seed "$SEED" --mix write --metric cos \
        --threads 3 --effort-grid "$EFFORT_GRID" --label "${LABEL:-$s}" --params "$params" --work "$w" --out "$o" "$@" >> "$R/console.txt" 2>&1 8>&- 9>&- &
    pid=$!; DRIVER="$pid"
    [ "$n" != "$N" ] || release_after_answers "$pid"  # the caller holds the lock
    wait "$pid" || rc=3
    DRIVER=""
    rm -rf "$w"; return "$rc"
}

timed() { # table name : the quiet rule around one counted run
    local table="$1" s="$2" a b q before mean spike mon rc=0
    [ ! -f "$R/RAN" ] || refuse "$OUT has a counted run already"
    [ -s "$TRUTH" ] || refuse "no truth file $TRUTH"
    [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || refuse "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
    q="${HUMEM_HOST_CPU:-}"; [ "${q%.0}" = 4 ] || refuse "the claim must be 4 cpu, is ${HUMEM_HOST_CPU:-none}" 5
    exec 9> "$R/lock"; flock -n 9 || refuse "$OUT is running already"
    [ -s "$POOL" ] || refuse "no pool file $POOL"
    programs | cmp -s - "$WORK/programs.sha256" || refuse "the programs are not those of the smoke run"
    cat "$WORK/programs.sha256" >> "$R/env.txt"
    local max; max="$(cat "$cg/memory.max" 2> /dev/null || echo max)"  # the claim's own limit, not what neighbours use
    [ "$max" = max ] || [ "$max" -ge $((N * 3072 + 3 * (1 << 30))) ] || refuse "a memory limit of $max bytes cannot hold the tuning answers"
    lock_answers  # before the quiet minute and the load record: the wait is not part of the run
    a="$(snap)"; sleep "$QUIET_SECONDS"; before="$(other_cores "$a" "$(snap)")"
    echo "other cores before $before, loadavg $(cat /proc/loadavg)" >> "$R/env.txt"
    : > "$R/result.jsonl"
    watch_load > "$R/load.tsv" 9>&- & mon=$!
    a="$(snap)"; LABEL="$OUT" one "$table" "$s" "$N" "$OPS" "$TRUTH" "$R/result.jsonl" --cpus "$allowed" 9>&- || rc=$?
    b="$(snap)"; kill "$mon" 2> /dev/null || true; wait "$mon" 2> /dev/null || true
    mean="$(other_cores "$a" "$b")"; spike="$(cut -f2 "$R/load.tsv" | sort -g | tail -n 1)"
    exec 8>&-
    echo "other cores during the run: mean $mean, largest minute ${spike:-none}, loadavg after $(cat /proc/loadavg)" >> "$R/env.txt"
    [ "$rc" = 0 ] || [ "$ANSWERED" = 1 ] || refuse "$s: the driver stopped before the index was opened (see console.txt): run it again"
    if [ "$rc" != 0 ] || [ "$(wc -l < "$R/result.jsonl")" != 1 ]; then echo "program failed" > "$R/RAN"; fail "$s: no result row (exit $rc)"; fi
    echo "result" > "$R/RAN"
    uv run --no-project python -I "$B/summarize.py" "$R/result.jsonl" | tee -a "$R/console.txt"
}

case "$OUT" in
    pool)
        [ ! -f "$POOL" ] || refuse "the pool file exists: $POOL"
        io=(); command -v ionice > /dev/null && io=(ionice -c 3)
        set -o pipefail; "${io[@]}" nice -n 19 bash ./build.sh "$POOL" 2>&1 | tee -a "$R/console.txt" || fail pool "${PIPESTATUS[0]}" ;;
    truth)
        [ -s "$POOL" ] || refuse "run OUT=pool first"
        [ ! -f "$TRUTH" ] || refuse "the truth file exists: $TRUTH"
        exec 8> "$WORK/answers.lock"; flock 8
        nice -n 19 "$D" gen --pool "$POOL" --queries "$QUERIES" --n "$N" --ops "$OPS" --mix write --metric cos --seed "$SEED" --out "$TRUTH.part" >> "$R/console.txt" 2>&1 || fail truth
        mv "$TRUTH.part" "$TRUTH"; sha256sum "$TRUTH" | tee -a "$R/console.txt" ;;
    smoke)
        [ -s "$POOL" ] || refuse "run OUT=pool first"
        rm -f "$R/PASS"; : > "$R/result.jsonl"; t="$WORK/tmp/truth-smoke.bin"
        "$D" gen --pool "$POOL" --queries "$QUERIES" --n "$SMOKE_N" --ops "$SMOKE_OPS" --mix write --metric cos --seed "$SEED" --out "$t" >> "$R/console.txt" 2>&1 || fail truth
        for s in $LIBRARIES; do one picked.tsv "$s" "$SMOKE_N" "$SMOKE_OPS" "$t" "$R/result.jsonl" || fail "smoke $s"; done
        got=$(wc -l < "$R/result.jsonl"); [ "$got" = 6 ] || fail "smoke has $got rows of 6"
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || fail "a deleted row came back"
        programs > "$WORK/programs.sha256" ;;
    summary)
        shopt -s nullglob; good=()
        for f in "$HERE"/results/*-r[1-5]/result.jsonl; do [[ "$f" != *-aging-r* ]] || continue; [ "$(cat "${f%/result.jsonl}/RAN" 2> /dev/null)" != result ] || good+=("$f"); done
        [ "${#good[@]}" -gt 0 ] || refuse "no counted run to summarize"
        uv run --no-project python -I "$B/summarize.py" "${good[@]}" > "$R/runs.md" || fail summary
        {   cat "$R/runs.md"; printf '\n| run | cores used by other programs, largest minute |\n|---|---|\n'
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
