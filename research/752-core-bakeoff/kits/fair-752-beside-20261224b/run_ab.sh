#!/usr/bin/env bash
# Several searching threads beside one writing thread, the picked settings of the fair round (humemai/tiervec#752). The Worker starts it as
# `bash ./run_ab.sh` with OUT=<label>.
#   build             build the driver, faiss, and rabitq at DRIVER_SHA; copy the other four adapters that fair-752-1m-20261224 built (untimed)
#   truth             the exact answers of the stream (untimed)
#   smoke             every library at a small size with 4 searching threads: a row exists, no deleted row came back, the lock is the expected one
#   <library>-beside  1, 2, and 4 searching threads at the usual and at the busy search rate: six runs of one library; any order, one at a time
#   summary           the table of every run
# A label that has a counted run (RAN) is never run again. Results: results/$OUT/{result.jsonl, console.txt, env.txt, load.tsv, RAN}.
# Exit: 0 ran (the row says whether the limits are met), 2 usage or SHA256SUMS, 3 the program failed, 4 precondition (run it again), 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "bad label $OUT" >&2; exit 2; }
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
R="$HERE/results/$OUT"; mkdir -p "$R"
refuse() { echo "BESIDE FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-4}"; }
fail() { refuse "$1" "${2:-3}"; }
mkdir -p "$WORK/tmp"
case "$(stat -f -c %T "$WORK")" in tmpfs | ramfs) refuse "WORK is in memory ($WORK): its files would count as memory of the runs" ;; esac
[ "$(realpath "$WORK")" != "$(realpath "$FINAL_WORK")" ] || refuse "WORK is the final's work folder"
export TMPDIR="$WORK/tmp"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
[ ! -f "$R/env.txt" ] || cat "$R/env.txt" >> "$R/attempts.log"
{ date -Is; hostname; echo "label $OUT sha $TIERVEC_SHA driver $DRIVER_SHA quota ${HUMEM_HOST_CPU:-none} cpus $allowed"
  echo "cpu.max $(cat "$cg/cpu.max" 2> /dev/null || echo unknown)"; cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; } > "$R/env.txt"
BIN="$WORK/bin"; D="$BIN/bakeoff"
B="$FINAL_WORK/tiervec/research/752-core-bakeoff"
LIBRARIES="tiervec diskann3 faiss rabitq vsag qdrant"
TRUTH="$WORK/truth-write-$N-$OPS-s$SEED.bin"
built() { [ -s "$HERE/results/build/built.sha256" ] && sha256sum --quiet -c "$HERE/results/build/built.sha256" > /dev/null 2>&1; }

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

truth() { # truth n ops : written under another name first
    "$D" gen --pool "$POOL" --queries "$QUERIES" --n "$2" --ops "$3" --mix write --metric cos --seed "$SEED" --out "$1.tmp" >> "$R/console.txt" 2>&1 && mv "$1.tmp" "$1"
}
one() { # library truth n ops searching-threads usual|busy out extra... : one run of the picked setting of a library
    local lib="$1" t="$2" n="$3" ops="$4" threads="$5" load="$6" o="$7" params w rc=0 rate=(); shift 7
    params="$(awk -F'\t' -v s="$lib" '$1==s{print $3}' picked.tsv)"
    [ -n "$params" ] || { echo "no setting of $lib in picked.tsv" >&2; return 2; }
    [ "$load" != busy ] || rate=(--search-rate "$BUSY_SEARCH_RATE")
    w="$WORK/run/$OUT-$lib"; rm -rf "$w"; mkdir -p "$w"
    TMPDIR="$w" "$D" beside --adapter "$BIN/libbk_$lib.so" --pool "$POOL" --queries "$QUERIES" --truth "$t" --n "$n" --ops "$ops" --seed "$SEED" --mix write --metric cos \
        --threads 3 --effort-grid "$EFFORT_GRID" --search-threads "$threads" --extra-keys 1 "${rate[@]}" --label "$lib-$load-t$threads" --params "$params" --out "$o" "$@" \
        >> "$R/console.txt" 2>&1 || rc=3
    rm -rf "$w"; return "$rc"
}

if [ "$OUT" = build ]; then
    [ "$(cat "$FINAL_WORK/BUILT" 2> /dev/null)" = "$TIERVEC_SHA" ] || refuse "the final's work folder is not built at $TIERVEC_SHA"
    cmp -s picked.tsv "$FINAL_KIT/results/pick/picked.tsv" || refuse "picked.tsv differs from $FINAL_KIT/results/pick/picked.tsv"
    mkdir -p "$BIN"; rm -f "$R/built.sha256" "$R/built.sha256.tmp"
    SRC="$WORK/tiervec"
    [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC"
    git -C "$SRC" fetch -q origin && git -C "$SRC" checkout -q --detach "$DRIVER_SHA" || fail "checkout of $DRIVER_SHA"
    # include/ is not compared: DRIVER_SHA adds comments and an optional capability to bakeoff.h, no declaration (BK_ABI_VERSION is checked at load)
    # the copied adapters must be what DRIVER_SHA has, and the stream the same; faiss and rabitq changed (parallel searches) and are built here
    A=research/752-core-bakeoff/adapters
    git -C "$SRC" diff --quiet "$TIERVEC_SHA" "$DRIVER_SHA" -- "$A" research/stream-common ":(exclude)$A/faiss" ":(exclude)$A/rabitq" ||
        fail "a copied adapter or the stream code differs between the two commits"
    (cd "$SRC/research/752-core-bakeoff" && CARGO_TARGET_DIR="$WORK/target" cargo build --release --locked -j 4) > "$R/build.log" 2>&1 || { tail -n 30 "$R/build.log"; fail build; }
    # FAISS itself is read from the final's work folder; RaBitQ-Library is built in a tree, so its source is copied first
    rm -rf "$WORK/third/rabitq"  # a copy of an earlier try has read-only files under .git
    mkdir -p "$WORK/third/rabitq/src" && cp -a "$FINAL_WORK/third/rabitq/src/." "$WORK/third/rabitq/src/" || fail "copy of the RaBitQ source"
    { make -B -C "$SRC/$A/faiss" FAISS_ROOT="$FINAL_WORK/third/faiss" && JOBS=4 make -B -C "$SRC/$A/rabitq" RABITQ_ROOT="$WORK/third/rabitq"; } >> "$R/build.log" 2>&1 || { tail -n 30 "$R/build.log"; fail "build of faiss or rabitq"; }
    copy() { cp "$1" "$BIN/$2.new" && [ "$(sha256sum < "$1")" = "$(sha256sum < "$BIN/$2.new")" ] && mv "$BIN/$2.new" "$BIN/$2" || fail "copy of $1"; }
    copy "$WORK/target/release/bakeoff" bakeoff
    for a in tiervec qdrant diskann3; do copy "$B/adapters/$a/target/release/libbk_$a.so" "libbk_$a.so"; done
    copy "$B/adapters/vsag/build/libbk_vsag.so" libbk_vsag.so
    for a in faiss rabitq; do
        copy "$SRC/$A/$a/build/libbk_$a.so" "libbk_$a.so"
        params="$(awk -F'\t' -v s="$a" '$1==s{print $3}' picked.tsv)"  # the setting that is measured
        mkdir -p "$WORK/tmp/conformance-$a"
        "$BIN/bakeoff" conformance --adapter "$BIN/libbk_$a.so" --work "$WORK/tmp/conformance-$a" --params "$params" > "$R/conformance-$a.txt" 2>&1 || fail "conformance $a"
    done
    deps="$(ldd "$BIN"/libbk_*.so)" || fail "ldd of the copies"
    case "$deps" in *"not found"*) fail "a library that an adapter loads is missing" ;; esac
    loaded="$(echo "$deps" | awk -v d="$FINAL_WORK/" '$2=="=>" && index($3,d)==1{print $3}' | sort -u)"
    for n in libvsag libopenblas; do case "$loaded" in *"/$n."*) ;; *) fail "$n is not loaded from the final's work folder" ;; esac; done
    # the driver, the copies, and the libraries that they load from the final's work folder (read there, not copied)
    sha256sum "$BIN/bakeoff" "$BIN"/libbk_*.so $loaded > "$R/built.sha256.tmp" && mv "$R/built.sha256.tmp" "$R/built.sha256" || fail checksums
    cat "$R/built.sha256"; echo "BESIDE PASS build" | tee -a "$R/console.txt"; exit 0
fi
[ "$OUT" = summary ] || built || refuse "run OUT=build first, or a built file differs from results/build/built.sha256"

case "$OUT" in
    truth)
        truth "$TRUTH" "$N" "$OPS" || fail truth ;;
    smoke)
        rm -f "$R/PASS"; : > "$R/result.jsonl"
        truth "$WORK/smoke-truth.bin" "$SMOKE_N" "$SMOKE_OPS" || fail truth
        for l in $LIBRARIES; do
            one "$l" "$WORK/smoke-truth.bin" "$SMOKE_N" "$SMOKE_OPS" 4 busy "$R/result.jsonl" || fail "smoke $l"
            row="$(tail -n 1 "$R/result.jsonl")"
            case "$l" in faiss | rabitq) want='"search_lock":"shared' ;; *) want='"search_lock":"none"' ;; esac
            case "$row" in *"$want"*) ;; *) fail "smoke $l: the lock is not the expected one ($want)" ;; esac
        done
        got=$(wc -l < "$R/result.jsonl"); [ "$got" = 6 ] || fail "smoke has $got rows of 6"
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || fail "a deleted row came back" ;;
    summary)
        shopt -s nullglob; good=()
        for d in "$HERE"/results/*-beside "$HERE"/results/*-beside-r2; do [ "$(cat "$d/RAN" 2> /dev/null)" != result ] || good+=("$d/result.jsonl"); done
        [ "${#good[@]}" -gt 0 ] || refuse "no counted run to summarize"
        {   printf '## Searching threads beside one writing thread, 100,000 rows, the picked settings of the fair round\n\n'
            uv run --no-project python -I -B "$HERE/summarize_beside.py" "${good[@]}" || fail summary  # set -e is off in a group before ||
            printf '\n| label | run |\n|---|---|\n'
            for l in $LIBRARIES; do for d in "$HERE/results/$l-beside" "$HERE/results/$l-beside-r2"; do
                [[ "$d" != *-r2 || -d "$d" ]] || continue
                s="$(cat "$d/RAN" 2> /dev/null || true)"
                if [ -z "$s" ]; then s="NOT COUNTED (not run, still running, or stopped)"; elif [ "$s" != result ]; then s="FAILED: $s"; fi
                echo "| ${d##*/} | $s |"
            done; done
            printf '\n| label | cores used by other programs, largest minute |\n|---|---|\n'
            for f in "${good[@]}"; do d="${f%/result.jsonl}"; echo "| ${d##*/} | $(cut -f2 "$d/load.tsv" | sort -g | tail -n 1) |"; done
        } > "$R/table.md" || fail summary
        cat "$R/table.md" ;;
    *-beside | *-beside-r2)  # -r2: the same runs again
        lib="${OUT%-r2}"; lib="${lib%-beside}"
        [ -f "$HERE/results/smoke/PASS" ] || refuse "run OUT=smoke first: it has not passed"
        case " $LIBRARIES " in *" $lib "*) ;; *) refuse "unknown label $OUT" 2 ;; esac
        [ ! -f "$R/RAN" ] || refuse "$OUT has a counted run already"
        [ -s "$TRUTH" ] || refuse "run OUT=truth first"
        [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || refuse "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
        q="${HUMEM_HOST_CPU:-}"; [ "${q%.0}" = 8 ] || refuse "the claim must be 8 cpu, is ${HUMEM_HOST_CPU:-none}" 5
        exec 8> "$WORK/runs.lock"; flock -n 8 || refuse "another run of this kit is going: one at a time"
        : > "$R/result.jsonl"
        watch_load > "$R/load.tsv" 8>&- & mon=$!
        a="$(snap)"; rc=0
        for load in usual busy; do for t in $SEARCH_THREADS; do
            one "$lib" "$TRUTH" "$N" "$OPS" "$t" "$load" "$R/result.jsonl" --cpus "$allowed" 8>&- || { rc=3; break 2; }
        done; done
        b="$(snap)"; kill "$mon" 2> /dev/null || true; wait "$mon" 2> /dev/null || true
        echo "other cores during the runs: mean $(other_cores "$a" "$b"), loadavg after $(cat /proc/loadavg)" >> "$R/env.txt"
        if [ "$rc" != 0 ] || [ "$(wc -l < "$R/result.jsonl")" != "$((2 * $(wc -w <<< "$SEARCH_THREADS")))" ]; then echo "program failed" > "$R/RAN"; fail "$lib: a run gave no result row (exit $rc)"; fi
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || { echo "a deleted row came back" > "$R/RAN"; fail "a deleted row came back"; }
        echo "result" > "$R/RAN"
        # the run has counted: a table that cannot be printed now is made again by OUT=summary
        uv run --no-project python -I -B "$HERE/summarize_beside.py" "$R/result.jsonl" | tee -a "$R/console.txt" || echo "no table printed; OUT=summary makes it" >&2 ;;
    *) echo "unknown OUT $OUT" >&2; exit 2 ;;
esac
[ "$OUT" != smoke ] || : > "$R/PASS"
echo "BESIDE PASS $OUT" | tee -a "$R/console.txt"
