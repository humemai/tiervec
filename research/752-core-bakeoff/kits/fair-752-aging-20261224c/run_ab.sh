#!/usr/bin/env bash
# The aging runs of the fair round's picked settings (humemai/tiervec#752). The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
#   link             copy the driver and the six adapters that fair-752-1m-20261224 built into this kit's work folder, checksums compared (untimed)
#   truth            the derived pool file of the aging stream and its exact answers (untimed)
#   smoke            every picked setting at the small aging size: a row exists and no deleted row came back (untimed)
#   <library>-aging  one run of the aging stream with the picked setting of a library; any order, four at a time
#   summary          the table of every run, and what else ran beside each
# Runs may share the host: nothing is refused for other programs. load.tsv keeps what ran beside each run. A label that has a counted run (RAN) is never run again.
# Results: results/$OUT/{result.jsonl, console.txt, env.txt, load.tsv, RAN}. Exit: 0 ran (the row says whether the limits are met), 2 usage or
# SHA256SUMS, 3 the program failed, 4 precondition (run it again), 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "bad label $OUT" >&2; exit 2; }
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.local/bin:$PATH"
R="$HERE/results/$OUT"; mkdir -p "$R"
refuse() { echo "AGING FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-4}"; }
fail() { refuse "$1" "${2:-3}"; }
mkdir -p "$WORK/tmp"
case "$(stat -f -c %T "$WORK")" in tmpfs | ramfs) refuse "WORK is in memory ($WORK): its files would count as memory of the runs" ;; esac
[ "$(realpath "$WORK")" != "$(realpath "$FINAL_WORK")" ] || refuse "WORK is the final's work folder"
export TMPDIR="$WORK/tmp"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
[ ! -f "$R/env.txt" ] || cat "$R/env.txt" >> "$R/attempts.log"
{ date -Is; hostname; echo "label $OUT sha $TIERVEC_SHA quota ${HUMEM_HOST_CPU:-none} cpus $allowed"; echo "cpu.max $(cat "$cg/cpu.max" 2> /dev/null || echo unknown)"
  cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; } > "$R/env.txt"
BIN="$WORK/bin"; D="$BIN/bakeoff"
B="$FINAL_WORK/tiervec/research/752-core-bakeoff"
LIBRARIES="tiervec diskann3 faiss rabitq vsag qdrant"
POOL_AGING="$WORK/aging-pool-$N-$OPS-s$SEED.bin"
TRUTH="$WORK/truth-aging-$N-$OPS-s$SEED-w$SETTLE_OPS.bin"
linked() { [ -s "$HERE/results/link/built.sha256" ] && sha256sum --quiet -c "$HERE/results/link/built.sha256" > /dev/null 2>&1; }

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

stream() { # pool truth n ops settle : the derived pool file and the exact answers, each written under another name first
    "$D" aging-pool --pool "$POOL" --out "$1.tmp" --n "$3" --ops "$4" --seed "$SEED" --settle-ops "$5" >> "$R/console.txt" 2>&1 && mv "$1.tmp" "$1" &&
    "$D" gen --pool "$1" --queries "$QUERIES" --n "$3" --ops "$4" --mix aging --metric cos --seed "$SEED" --settle-ops "$5" --out "$2.tmp" >> "$R/console.txt" 2>&1 && mv "$2.tmp" "$2"
}
one() { # library pool truth n ops out extra... : one run of the picked setting of a library
    local lib="$1" p="$2" t="$3" n="$4" ops="$5" o="$6" params w rc=0; shift 6
    params="$(awk -F'\t' -v s="$lib" '$1==s{print $3}' picked.tsv)"
    [ -n "$params" ] || { echo "no setting of $lib in picked.tsv" >&2; return 2; }
    w="$WORK/run/$OUT-$lib"; rm -rf "$w"; mkdir -p "$w"
    TMPDIR="$w" "$D" run --adapter "$BIN/libbk_$lib.so" --pool "$p" --queries "$QUERIES" --truth "$t" --n "$n" --ops "$ops" --seed "$SEED" --mix aging --metric cos \
        --threads "$THREADS" --effort-grid "$EFFORT_GRID" --label "${LABEL:-$lib}" --params "$params" --work "$w" --out "$o" "$@" >> "$R/console.txt" 2>&1 || rc=3
    rm -rf "$w"; return "$rc"
}

if [ "$OUT" = link ]; then
    [ "$(cat "$FINAL_WORK/BUILT" 2> /dev/null)" = "$TIERVEC_SHA" ] || refuse "the final's work folder is not built at $TIERVEC_SHA"
    cmp -s picked.tsv "$FINAL_KIT/results/pick/picked.tsv" || refuse "picked.tsv differs from $FINAL_KIT/results/pick/picked.tsv"
    mkdir -p "$BIN"; rm -f "$R/built.sha256" "$R/built.sha256.tmp"
    copy() { cp "$1" "$BIN/$2.new" && [ "$(sha256sum < "$1")" = "$(sha256sum < "$BIN/$2.new")" ] && mv "$BIN/$2.new" "$BIN/$2" || fail "copy of $1"; }
    copy "$B/target/release/bakeoff" bakeoff
    for a in tiervec qdrant diskann3; do copy "$B/adapters/$a/target/release/libbk_$a.so" "libbk_$a.so"; done
    for a in faiss vsag rabitq; do copy "$B/adapters/$a/build/libbk_$a.so" "libbk_$a.so"; done
    copy "$B/summarize.py" summarize.py
    deps="$(ldd "$BIN"/libbk_*.so)" || fail "ldd of the copies"
    case "$deps" in *"not found"*) fail "a library that an adapter loads is missing" ;; esac
    loaded="$(echo "$deps" | awk -v d="$FINAL_WORK/" '$2=="=>" && index($3,d)==1{print $3}' | sort -u)"
    for n in libvsag libopenblas; do case "$loaded" in *"/$n."*) ;; *) fail "$n is not loaded from the final's work folder" ;; esac; done
    # the copies, and the libraries that they load from the final's work folder (read there, not copied)
    sha256sum "$BIN/bakeoff" "$BIN/summarize.py" "$BIN"/libbk_*.so $loaded > "$R/built.sha256.tmp" && mv "$R/built.sha256.tmp" "$R/built.sha256" || fail checksums
    cat "$R/built.sha256"; echo "AGING PASS link" | tee -a "$R/console.txt"; exit 0
fi
{ [ "$OUT" = summary ] && grep "/bin/summarize.py$" "$HERE/results/link/built.sha256" | sha256sum --quiet -c > /dev/null 2>&1; } || linked || refuse "run OUT=link first, or a built file differs from results/link/built.sha256"

case "$OUT" in
    truth)
        stream "$POOL_AGING" "$TRUTH" "$N" "$OPS" "$SETTLE_OPS" || fail truth ;;
    smoke)
        rm -f "$R/PASS"; : > "$R/result.jsonl"
        stream "$WORK/smoke-pool.bin" "$WORK/smoke-truth.bin" "$SMOKE_N" "$SMOKE_OPS" "$SMOKE_SETTLE_OPS" || fail truth
        for l in $LIBRARIES; do
            one "$l" "$WORK/smoke-pool.bin" "$WORK/smoke-truth.bin" "$SMOKE_N" "$SMOKE_OPS" "$R/result.jsonl" --settle-ops "$SMOKE_SETTLE_OPS" || fail "smoke $l"
        done
        got=$(wc -l < "$R/result.jsonl"); [ "$got" = 6 ] || fail "smoke has $got rows of 6"
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || fail "a deleted row came back" ;;
    summary)
        shopt -s nullglob; files=("$HERE"/results/*-aging/result.jsonl "$HERE"/results/*-aging-r2/result.jsonl)
        [ "${#files[@]}" -gt 0 ] || refuse "no run to summarize"
        good=(); for f in "${files[@]}"; do [ "$(cat "${f%/result.jsonl}/RAN" 2> /dev/null)" != result ] || good+=("$f"); done
        [ "${#good[@]}" -gt 0 ] || refuse "no counted run to summarize"
        uv run --no-project python -I -B "$BIN/summarize.py" "${good[@]}" > "$R/runs.md" || fail summary
        {   printf '## Aging, 100,000 rows: the picked settings of the fair round. Runs may have shared the host, so read the times beside the load below.\n\n'
            cat "$R/runs.md"
            printf '\n| label | run |\n|---|---|\n'
            for l in $LIBRARIES; do for d in "$HERE/results/$l-aging" "$HERE/results/$l-aging-r2"; do
                [[ "$d" != *-r2 || -d "$d" ]] || continue
                s="$(cat "$d/RAN" 2> /dev/null || true)"
                if [ -z "$s" ]; then s="NOT COUNTED (not run, still running, or stopped)"; elif [ "$s" != result ]; then s="FAILED: $s"; fi
                echo "| ${d##*/} | $s |"
            done; done
            printf '\n| run | cores used by other programs, largest minute |\n|---|---|\n'
            for f in "${files[@]}"; do d="${f%/result.jsonl}"; echo "| ${d##*/} | $(cut -f2 "$d/load.tsv" | sort -g | tail -n 1) |"; done
        } > "$R/table.md" || fail summary
        cat "$R/table.md" ;;
    *-aging | *-aging-r2)  # -r2: the same run again, for a shared run that missed a time limit
        lib="${OUT%-r2}"; lib="${lib%-aging}"
        [ -f "$HERE/results/smoke/PASS" ] || refuse "run OUT=smoke first: it has not passed"
        case " $LIBRARIES " in *" $lib "*) ;; *) refuse "unknown label $OUT" 2 ;; esac
        [ ! -f "$R/RAN" ] || refuse "$OUT has a counted run already"
        [ -s "$TRUTH" ] && [ -s "$POOL_AGING" ] || refuse "run OUT=truth first"
        [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || refuse "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
        q="${HUMEM_HOST_CPU:-}"; [ "${q%.0}" = "$CLAIM_CPU" ] || refuse "the claim must be $CLAIM_CPU cpu, is ${HUMEM_HOST_CPU:-none}" 5
        exec 9> "$R/lock"; flock -n 9 || refuse "$OUT is running already"
        exec 8> "$WORK/runs.lock"; mode=-s; [[ "$OUT" != *-r2 ]] || mode=-x; flock "$mode" -n 8 || refuse "a -r2 run runs without other runs of this kit: one of them is going"
        : > "$R/result.jsonl"; rc=0
        watch_load > "$R/load.tsv" 9>&- 8>&- & mon=$!
        held() { echo "quota $1: $(grep -E '^(nr_periods|nr_throttled|throttled_usec) ' "$cg/cpu.stat" 2> /dev/null | tr '\n' ' ')" >> "$R/env.txt"; }
        held "before the run"; a="$(snap)"; LABEL="$OUT" one "$lib" "$POOL_AGING" "$TRUTH" "$N" "$OPS" "$R/result.jsonl" --settle-ops "$SETTLE_OPS" --cpus "$allowed" 9>&- || rc=$?
        b="$(snap)"; held "after the run"; kill "$mon" 2> /dev/null || true; wait "$mon" 2> /dev/null || true
        echo "other cores during the run: mean $(other_cores "$a" "$b"), loadavg after $(cat /proc/loadavg)" >> "$R/env.txt"
        if [ "$rc" != 0 ] || [ "$(wc -l < "$R/result.jsonl")" != 1 ]; then echo "program failed" > "$R/RAN"; fail "$lib: no result row (exit $rc)"; fi
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || { echo "a deleted row came back" > "$R/RAN"; fail "a deleted row came back"; }
        echo "result" > "$R/RAN"
        uv run --no-project python -I -B "$BIN/summarize.py" "$R/result.jsonl" | tee -a "$R/console.txt" ;;
    *) echo "unknown OUT $OUT" >&2; exit 2 ;;
esac
[ "$OUT" != smoke ] || : > "$R/PASS"
echo "AGING PASS $OUT" | tee -a "$R/console.txt"
