#!/usr/bin/env bash
# The fair round of humemai/tiervec#752. The same script serves both kits; config.env says which one this is (KIND). The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
#   build            clone at the pin, fetch and build the driver and the six adapters, conformance of each (untimed)
#   truth            the exact answers of this kit's stream, made by its own driver with its own seed (untimed)
#   pick             final kit: the one setting of each library, by results/pick.py over the tune kit's results (untimed)
#   smoke            every setting at 20,000 vectors, 2,000 operations: a row exists and no deleted row came back (untimed)
#   <setting>-write  tune kit: one run of one setting of settings.tsv (timed)
#   <library>-r<N>   final kit: round N of the picked setting of a library, in the order of ORDER (timed)
#   summary          the table of every run
# The final's timed runs are alone on the host: a run refuses to start when other programs use more than QUIET_MAX_CORES cores, and does not count
# when they did so on average during it (or more than SPIKE_MAX_CORES in any minute). The tune kit's runs may share the host, two at a time: they
# only choose between the settings of one library, and load.tsv keeps what ran beside them. A label that has a counted run (RAN) is never run again.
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
for v in TIERVEC_SHA WORK POOL QUERIES; do [ "${!v}" != SET_ME ] || refuse "$v is not set in config.env"; done
[ "$KIND" != final ] || { [ "$TUNE_KIT" != SET_ME ] && [ "$TUNE_KIT_TIERVEC" != SET_ME ]; } || refuse "TUNE_KIT or TUNE_KIT_TIERVEC is not set in config.env"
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
over() { awk -v a="$1" -v b="$2" 'BEGIN{exit !(a>b)}'; }
watch_load() { # one line a minute, and one for the rest at the end when it is 20 seconds or more: seconds, other cores, loadavg
    local a b s start; a="$(snap)"; start="${a%%.*}"
    window() { b="$(snap)"; s=$((${b%%.*} - start)); echo -e "$s\t$(other_cores "$a" "$b")\t$(cut -d' ' -f1-3 /proc/loadavg)"; a="$b"; }
    trap 'kill "${nap:-}" 2> /dev/null || true; b="$(snap)"; [ $((${b%%.*} - ${a%%.*})) -lt 20 ] || window; exit 0' TERM
    while :; do sleep 60 & nap=$!; wait "$nap"; window; done
}

if [ "$OUT" = build ]; then
    [ -d "$SRC/.git" ] || git clone -q https://github.com/humemai/tiervec.git "$SRC"
    git -C "$SRC" fetch -q origin; git -C "$SRC" checkout -q --detach "$TIERVEC_SHA"
    mkdir -p "$THIRD"; rm -f "$WORK/BUILT"
    crate() { (cd "$1" && cargo build --release --locked); }  # from the crate's folder: its rust-toolchain.toml names the compiler
    (
        crate "$B" && crate "$B/adapters/tiervec" && crate "$B/adapters/qdrant" && crate "$B/adapters/diskann3" &&
        bash "$B/adapters/faiss/fetch.sh" && bash "$B/adapters/faiss/build-deps.sh" && make -C "$B/adapters/faiss" &&
        bash "$B/adapters/vsag/fetch.sh" && bash "$B/adapters/vsag/build-deps.sh" && make -C "$B/adapters/vsag" &&
        bash "$B/adapters/rabitq/fetch.sh" && make -C "$B/adapters/rabitq"
    ) > "$R/build.log" 2>&1 || { tail -n 30 "$R/build.log"; fail build; }
    for a in $LIBRARIES; do
        params='{}'; [ "$a" != faiss ] || params='{"index":"hnswsq","rerank_k":2000}'
        "$D" conformance --adapter "$(so_of "$a")" --work "$WORK/tmp" --params "$params" > "$R/conformance-$a.txt" 2>&1 || fail "conformance $a"
    done
    echo "$TIERVEC_SHA" > "$WORK/BUILT"; echo "FINAL PASS build" | tee -a "$R/console.txt"; exit 0
fi
[ "$(cat "$WORK/BUILT" 2> /dev/null)" = "$TIERVEC_SHA" ] || refuse "not built at $TIERVEC_SHA: run OUT=build"

one() { # table name n ops truth out extra... : one run of the row `name` of a settings table
    local table="$1" s="$2" n="$3" ops="$4" t="$5" o="$6" lib params w rc=0; shift 6
    lib="$(awk -F'\t' -v s="$s" '$1==s{print $2}' "$table")"; params="$(awk -F'\t' -v s="$s" '$1==s{print $3}' "$table")"
    [ -n "$lib" ] || { echo "no setting $s in $table" >&2; return 2; }
    w="$WORK/run/$OUT-$s"; rm -rf "$w"; mkdir -p "$w"
    TMPDIR="$w" "$D" run --adapter "$(so_of "$lib")" --pool "$POOL" --queries "$QUERIES" --truth "$t" --n "$n" --ops "$ops" --seed "$SEED" --mix write --metric cos \
        --threads 3 --effort-grid "$EFFORT_GRID" --label "${LABEL:-$s}" --params "$params" --work "$w" --out "$o" "$@" >> "$R/console.txt" 2>&1 || rc=3
    rm -rf "$w"; return "$rc"
}

timed() { # table name : the quiet rule around one counted run
    local table="$1" s="$2" a b q before mean spike mon rc=0 four c
    [ ! -f "$R/RAN" ] || refuse "$OUT has a counted run already"
    [ -s "$TRUTH" ] || refuse "no truth file $TRUTH"
    [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || refuse "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
    q="${HUMEM_HOST_CPU:-}"; [ "${q%.0}" = 8 ] || refuse "the claim must be 8 cpu, is ${HUMEM_HOST_CPU:-none}" 5
    four="$(four_cores "$allowed")" || refuse "no 4 physical cores in cpus $allowed" 5
    echo "run cpus $four of $allowed; thread siblings:$(for c in ${four//,/ }; do printf ' cpu%s=%s' "$c" "$(cat "/sys/devices/system/cpu/cpu$c/topology/thread_siblings_list")"; done)" >> "$R/env.txt"
    exec 9> "$WORK/timed.lock"; [ "$KIND" != final ] || flock -n 9 || refuse "another run of this kit is going"
    a="$(snap)"; sleep "$QUIET_SECONDS"; before="$(other_cores "$a" "$(snap)")"
    echo "other cores before $before, loadavg $(cat /proc/loadavg)" >> "$R/env.txt"
    [ "$KIND" != final ] || ! over "$before" "$QUIET_MAX_CORES" || refuse "not alone: other programs use $before cores (limit $QUIET_MAX_CORES)"
    : > "$R/result.jsonl"
    watch_load > "$R/load.tsv" 9>&- & mon=$!
    taskset -a -p -c "$four" $$ > /dev/null || refuse "cannot set the cpus $four" 5  # before the program starts: it and all its threads inherit the set
    a="$(snap)"; LABEL="$OUT" one "$table" "$s" "$N" "$OPS" "$TRUTH" "$R/result.jsonl" --cpus "$four" 9>&- || rc=$?
    b="$(snap)"; kill "$mon" 2> /dev/null || true; wait "$mon" 2> /dev/null || true
    mean="$(other_cores "$a" "$b")"; spike="$(cut -f2 "$R/load.tsv" | sort -g | tail -n 1)"
    echo "other cores during the run: mean $mean, largest minute ${spike:-none}, loadavg after $(cat /proc/loadavg)" >> "$R/env.txt"
    if [ "$KIND" = final ] && { over "$mean" "$QUIET_MAX_CORES" || over "${spike:-0}" "$SPIKE_MAX_CORES"; }; then
        mv "$R/result.jsonl" "$R/result.invalid.jsonl"; refuse "not alone during the run (mean $mean, largest minute ${spike:-none} cores): run it again"
    fi
    if [ "$rc" != 0 ] || [ "$(wc -l < "$R/result.jsonl")" != 1 ]; then echo "program failed" > "$R/RAN"; fail "$s: no result row (exit $rc)"; fi
    echo "result" > "$R/RAN"
    uv run --no-project python -I "$B/summarize.py" "$R/result.jsonl" | tee -a "$R/console.txt"
}

# the final's order: every library once in each round, at a different place each round
ORDER="vsag-r1 qdrant-r1 rabitq-r1 tiervec-r1 diskann3-r1 faiss-r1"
PICKED="$HERE/picked.tsv"  # the picked settings of the EX63 kit, copied; the step pick is not run

case "$OUT" in
    truth)
        "$D" gen --pool "$POOL" --queries "$QUERIES" --n "$N" --ops "$OPS" --mix write --metric cos --seed "$SEED" --out "$TRUTH" >> "$R/console.txt" 2>&1 || fail truth ;;
    pick)
        [ "$KIND" = final ] || refuse "pick belongs to the final kit" 2
        [ ! -f "$PICKED" ] || refuse "picked already: $PICKED"
        pin_of() { sed -n 's/^TIERVEC_SHA=//p' "$1/config.env"; }
        for k in "$TUNE_KIT" "$TUNE_KIT_TIERVEC"; do cmp -s settings.tsv "$k/settings.tsv" || refuse "$k has other settings"; done
        [ "$(pin_of "$TUNE_KIT_TIERVEC")" = "$TIERVEC_SHA" ] || refuse "tiervec was tuned at another pin"
        # the other libraries were tuned at an older commit of this repository: the driver, the stream and scorer it is built with, and their
        # adapters must be the same files in both
        old="$(pin_of "$TUNE_KIT")"; git -C "$SRC" cat-file -e "$old^{commit}" || refuse "the commit of the tune kit is not in $SRC: $old"
        same=("$B/src" "$B/include" "$B/Cargo.toml" "$B/Cargo.lock" "$B/rust-toolchain.toml" "$SRC/research/stream-common" "$B/adapters" ":(exclude)research/752-core-bakeoff/adapters/tiervec")
        for f in "${same[@]:0:7}"; do [ -e "$f" ] || refuse "no $f to compare"; done
        git -C "$SRC" diff --quiet "$old" "$TIERVEC_SHA" -- "${same[@]}" || refuse "the driver or an adapter changed since the tuning"
        uv run --no-project python -I "$B/results/pick.py" --settings settings.tsv --results "$TUNE_KIT/results" --results-of "tiervec=$TUNE_KIT_TIERVEC/results" --out "$PICKED" 2>&1 | tee -a "$R/console.txt" || fail pick ;;
    smoke)
        table=settings.tsv; [ "$KIND" = tune ] || table="$PICKED"; [ -s "$table" ] || refuse "run OUT=pick first"
        : > "$R/result.jsonl"; t="$WORK/truth-smoke.bin"
        "$D" gen --pool "$POOL" --queries "$QUERIES" --n 20000 --ops 2000 --mix write --metric cos --seed "$SEED" --out "$t" >> "$R/console.txt" 2>&1 || fail truth
        for s in $(cut -f1 "$table"); do one "$table" "$s" 20000 2000 "$t" "$R/result.jsonl" || fail "smoke $s"; done
        want=$(wc -l < "$table"); got=$(wc -l < "$R/result.jsonl"); [ "$want" = "$got" ] || fail "smoke has $got rows of $want"
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || fail "a deleted row came back" ;;
    summary)
        shopt -s nullglob; files=("$HERE"/results/*-write/result.jsonl "$HERE"/results/*-r[123]/result.jsonl)
        [ "${#files[@]}" -gt 0 ] || refuse "no run to summarize"
        { printf '## mini: a second machine'"'"'s view, one round. These times are never averaged with those of EX63.\n\n'; uv run --no-project python -I "$B/summarize.py" "${files[@]}"; } > "$R/table.md" || fail summary; cat "$R/table.md" ;;
    *-write)
        [ "$KIND" = tune ] || refuse "the final runs <library>-r<round>" 2
        timed settings.tsv "${OUT%-write}" ;;
    *-r[123])
        [ "$KIND" = final ] || refuse "the tune kit runs <setting>-write" 2
        [ -s "$PICKED" ] || refuse "run OUT=pick first"
        prev=""; found=""
        for l in $ORDER; do [ "$l" != "$OUT" ] || { found=1; break; }; prev="$l"; done
        [ -n "$found" ] || refuse "unknown label $OUT" 2
        [ -z "$prev" ] || [ -f "$HERE/results/$prev/RAN" ] || refuse "$prev runs before $OUT"
        timed "$PICKED" "${OUT%-r[123]}" ;;
    *) echo "unknown OUT $OUT" >&2; exit 2 ;;
esac
echo "FINAL PASS $OUT" | tee -a "$R/console.txt"
