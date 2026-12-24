#!/usr/bin/env bash
# The write mix on a second data set, the picked settings of the fair round (humemai/tiervec#752). The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
#   link             copy the driver and the six adapters that fair-752-1m-mini-20261224 built into this kit's work folder, checksums compared (untimed)
#   data             check the vector files, then write the pool file and the query file in the driver's form (untimed)
#   truth            the exact answers of the stream (untimed)
#   smoke            every picked setting at the small size: a row exists and no deleted row came back (untimed)
#   <library>-data2  one run of the write mix with the picked setting of a library; any order, one at a time, on 4 physical cores
#   summary          the table of every run, and what else ran beside each
# Runs may share the host with other jobs: nothing is refused for other programs. load.tsv keeps what ran beside each run. A label that has a counted run (RAN) is never run again.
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
refuse() { echo "DATA2 FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-4}"; }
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
POOL="$WORK/pool-$ROWS.bin"; QUERIES="$WORK/queries.bin"
TRUTH="$WORK/truth-write-$N-$OPS-s$SEED.bin"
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

# the run's CPU set on a host whose performance cores have two threads each: the first thread of each of the first 4 physical cores of the set given
four_cores() { # a CPU list such as 0-11
    local part c key seen=" " out="" n=0
    for part in ${1//,/ }; do
        for c in $(seq "${part%-*}" "${part#*-}"); do
            key="$(cat "/sys/devices/system/cpu/cpu$c/topology/thread_siblings_list")" || return 1
            case "$seen" in *" $key "*) continue ;; esac
            seen+="$key "; out+="${out:+,}$c"; n=$((n + 1))
            [ "$n" != 4 ] || { echo "$out"; return 0; }
        done
    done
    return 1
}
gen() { # truth n ops : the exact answers, written under another name first
    "$D" gen --pool "$POOL" --queries "$QUERIES" --n "$2" --ops "$3" --mix write --metric cos --seed "$SEED" --out "$1.tmp" >> "$R/console.txt" 2>&1 && mv "$1.tmp" "$1"
}
one() { # library truth n ops out extra... : one run of the picked setting of a library
    local lib="$1" t="$2" n="$3" ops="$4" o="$5" params w rc=0; shift 5
    params="$(awk -F'\t' -v s="$lib" '$1==s{print $3}' picked.tsv)"
    [ -n "$params" ] || { echo "no setting of $lib in picked.tsv" >&2; return 2; }
    w="$WORK/run/$OUT-$lib"; rm -rf "$w"; mkdir -p "$w"
    TMPDIR="$w" "$D" run --adapter "$BIN/libbk_$lib.so" --pool "$POOL" --queries "$QUERIES" --truth "$t" --n "$n" --ops "$ops" --seed "$SEED" --mix write --metric cos \
        --threads 3 --effort-grid "$EFFORT_GRID" --label "${LABEL:-$lib}" --params "$params" --work "$w" --out "$o" "$@" >> "$R/console.txt" 2>&1 || rc=3
    rm -rf "$w"; return "$rc"
}

if [ "$OUT" = link ]; then
    [ "$(cat "$FINAL_WORK/BUILT" 2> /dev/null)" = "$TIERVEC_SHA" ] || refuse "the final's work folder is not built at $TIERVEC_SHA"
    cmp -s picked.tsv "$FINAL_KIT/picked.tsv" || refuse "picked.tsv differs from $FINAL_KIT/picked.tsv"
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
    cat "$R/built.sha256"; echo "DATA2 PASS link" | tee -a "$R/console.txt"; exit 0
fi
{ [ "$OUT" = summary ] && grep "/bin/summarize.py$" "$HERE/results/link/built.sha256" | sha256sum --quiet -c > /dev/null 2>&1; } || linked || refuse "run OUT=link first, or a built file differs from results/link/built.sha256"
[ "$OUT" = summary ] || [ -f "$FINAL_KIT/results/$LAST_RUN/RAN" ] || refuse "the last timed run of the mini kit ($LAST_RUN) has not counted yet: it is alone on the host"

case "$OUT" in
    data)
        [ "$(sha256sum < "$VECTORS/corpus.f32" | cut -d' ' -f1)" = "$CORPUS_SHA" ] || refuse "corpus.f32 differs from its pin"
        [ "$(sha256sum < "$VECTORS/queries.f32" | cut -d' ' -f1)" = "$QUERIES_SHA" ] || refuse "queries.f32 differs from its pin"
        # the driver's form: rows and dimension as two 32-bit numbers, then the rows. The pool is the first ROWS passages. The driver reads 5,000
        # queries and the set has fewer: the file repeats them from the start, so the 1,000 tuning queries (the last) and the scored ones (the first) differ
        uv run --no-project python -I - "$VECTORS" "$POOL" "$QUERIES" "$ROWS" "$DIM" >> "$R/console.txt" 2>&1 <<'PY' || fail data
import os, struct, sys
src, pool, queries, rows, dim = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4]), int(sys.argv[5])
def write(path, count, body):
    with open(path + ".tmp", "wb") as f:
        f.write(struct.pack("<II", count, dim))
        for part in body:
            f.write(part)
    assert os.path.getsize(path + ".tmp") == 8 + count * dim * 4, path
    os.replace(path + ".tmp", path)
def head(path, size):
    with open(path, "rb") as f:
        while size:
            part = f.read(min(size, 1 << 24))
            assert part, "short file " + path
            size -= len(part)
            yield part
write(pool, rows, head(src + "/corpus.f32", rows * dim * 4))
q = open(src + "/queries.f32", "rb").read()
have = len(q) // (dim * 4)
# the tuning queries are rows 4000..4999 of the file written below and the scored ones rows 0..99: none of the same query
assert len(q) % (dim * 4) == 0 and have >= 1000 and all(i % have >= 100 for i in range(4000, 5000)), have
write(queries, 5000, [(q * (5000 // have + 1))[: 5000 * dim * 4]])
print("pool", rows, "rows; queries", have, "of the set, repeated to 5000; dimension", dim)
PY
        ;;
    truth)
        [ -s "$POOL" ] && [ -s "$QUERIES" ] || refuse "run OUT=data first"
        gen "$TRUTH" "$N" "$OPS" || fail truth ;;
    smoke)
        [ -s "$POOL" ] && [ -s "$QUERIES" ] || refuse "run OUT=data first"
        rm -f "$R/PASS"; : > "$R/result.jsonl"
        gen "$WORK/smoke-truth.bin" "$SMOKE_N" "$SMOKE_OPS" || fail truth
        for l in $LIBRARIES; do
            one "$l" "$WORK/smoke-truth.bin" "$SMOKE_N" "$SMOKE_OPS" "$R/result.jsonl" || fail "smoke $l"
        done
        got=$(wc -l < "$R/result.jsonl"); [ "$got" = 6 ] || fail "smoke has $got rows of 6"
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || fail "a deleted row came back" ;;
    summary)
        shopt -s nullglob; files=("$HERE"/results/*-data2/result.jsonl "$HERE"/results/*-data2-r2/result.jsonl)
        [ "${#files[@]}" -gt 0 ] || refuse "no run to summarize"
        good=(); for f in "${files[@]}"; do [ "$(cat "${f%/result.jsonl}/RAN" 2> /dev/null)" != result ] || good+=("$f"); done
        [ "${#good[@]}" -gt 0 ] || refuse "no counted run to summarize"
        uv run --no-project python -I -B "$BIN/summarize.py" "${good[@]}" > "$R/runs.md" || fail summary
        {   printf '## Write mix, 100,000 rows of a second data set (BGE-base-en-v1.5, BEIR NQ), the picked settings of the fair round. Runs may have shared the host.\n\n'
            cat "$R/runs.md"
            printf '\n| label | run |\n|---|---|\n'
            for l in $LIBRARIES; do for d in "$HERE/results/$l-data2" "$HERE/results/$l-data2-r2"; do
                [[ "$d" != *-r2 || -d "$d" ]] || continue
                s="$(cat "$d/RAN" 2> /dev/null || true)"
                if [ -z "$s" ]; then s="NOT COUNTED (not run, still running, or stopped)"; elif [ "$s" != result ]; then s="FAILED: $s"; fi
                echo "| ${d##*/} | $s |"
            done; done
            printf '\n| run | cores used by other programs, largest minute |\n|---|---|\n'
            for f in "${files[@]}"; do d="${f%/result.jsonl}"; echo "| ${d##*/} | $(cut -f2 "$d/load.tsv" | sort -g | tail -n 1) |"; done
        } > "$R/table.md" || fail summary
        cat "$R/table.md" ;;
    *-data2 | *-data2-r2)  # -r2: the same run again, for a shared run that missed a time limit
        lib="${OUT%-r2}"; lib="${lib%-data2}"
        [ -f "$HERE/results/smoke/PASS" ] || refuse "run OUT=smoke first: it has not passed"
        case " $LIBRARIES " in *" $lib "*) ;; *) refuse "unknown label $OUT" 2 ;; esac
        [ ! -f "$R/RAN" ] || refuse "$OUT has a counted run already"
        [ -s "$TRUTH" ] && [ -s "$POOL" ] || refuse "run OUT=truth first"
        [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || refuse "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
        q="${HUMEM_HOST_CPU:-}"; [ "${q%.0}" = 8 ] || refuse "the claim must be 8 cpu, is ${HUMEM_HOST_CPU:-none}" 5
        four="$(four_cores "$allowed")" || refuse "no 4 physical cores in cpus $allowed" 5
        echo "run cpus $four of $allowed" >> "$R/env.txt"
        exec 9> "$R/lock"; flock -n 9 || refuse "$OUT is running already"
        exec 8> "$WORK/runs.lock"; flock -x -n 8 || refuse "another run of this kit is going: one at a time"
        : > "$R/result.jsonl"; rc=0
        watch_load > "$R/load.tsv" 9>&- 8>&- & mon=$!
        taskset -a -p -c "$four" $$ > /dev/null || refuse "cannot set the cpus $four" 5  # before the program starts: it and all its threads inherit the set
        a="$(snap)"; LABEL="$OUT" one "$lib" "$TRUTH" "$N" "$OPS" "$R/result.jsonl" --cpus "$four" 9>&- || rc=$?
        b="$(snap)"; kill "$mon" 2> /dev/null || true; wait "$mon" 2> /dev/null || true
        echo "other cores during the run: mean $(other_cores "$a" "$b"), loadavg after $(cat /proc/loadavg)" >> "$R/env.txt"
        if [ "$rc" != 0 ] || [ "$(wc -l < "$R/result.jsonl")" != 1 ]; then echo "program failed" > "$R/RAN"; fail "$lib: no result row (exit $rc)"; fi
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || { echo "a deleted row came back" > "$R/RAN"; fail "a deleted row came back"; }
        echo "result" > "$R/RAN"
        uv run --no-project python -I -B "$BIN/summarize.py" "$R/result.jsonl" | tee -a "$R/console.txt" ;;
    *) echo "unknown OUT $OUT" >&2; exit 2 ;;
esac
[ "$OUT" != smoke ] || : > "$R/PASS"
echo "DATA2 PASS $OUT" | tee -a "$R/console.txt"
