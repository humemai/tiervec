#!/usr/bin/env bash
# The libraries whose adapters were repaired, one setting each at 1,000,000 vectors, to choose the best three for the final of the fair round of
# humemai/tiervec#752. The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
#   build            the repaired adapters at ADAPTER_SHA, built in this kit's own work folder, and their conformance (untimed)
#   smoke            every setting at 20,000 vectors, 2,000 operations: a row exists and no deleted row came back (untimed)
#   <setting>-r<N>   run N (1 to 3) of a row of settings.tsv (timed), in any order
#   summary          every measure of every counted run, one column a library, and the adapter commit
# The driver, the data, and the exact answers are those of fair-752-1m-20261224, read in its work folder (FINAL_WORK), which is never written.
# Each run may use 2 cores (a quota on the host's performance cores, no core of its own). Nothing is refused for other programs: load.tsv keeps
# what ran beside it, and env.txt how long the quota held the run back and the KIT_ overrides.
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
unset CARGO_TARGET_DIR
[ "$(realpath -m "$WORK")" != "$(realpath -m "$FINAL_WORK")" ] || refuse "WORK is the final's work folder"
export FAISS_ROOT="${KIT_FAISS_ROOT:-$FINAL_WORK/third/faiss}" VSAG_ROOT="${KIT_VSAG_ROOT:-$FINAL_WORK/third/vsag}"
RABITQ_SRC="${KIT_RABITQ_SRC:-$FINAL_WORK/third/rabitq/src}"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
[ ! -f "$R/env.txt" ] || cat "$R/env.txt" >> "$R/attempts.log"
{ date -Is; hostname; echo "label $OUT driver $TIERVEC_SHA adapters $ADAPTER_SHA quota ${HUMEM_HOST_CPU:-none} cpus $allowed"; echo "cpu.max $(cat "$cg/cpu.max" 2> /dev/null || echo unknown)"
  echo "KIT overrides: $(env | grep '^KIT_' | sort | tr '\n' ' ')"
  cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; } > "$R/env.txt"
D="$FINAL_WORK/tiervec/research/752-core-bakeoff/target/release/bakeoff"
SRC="$WORK/src"; A="$WORK/adapters-$ADAPTER_SHA/research/752-core-bakeoff/adapters"
so_of() { case "$1" in
    qdrant | diskann3) echo "$A/$1/target/release/libbk_$1.so" ;;
    faiss | vsag | rabitq) echo "$A/$1/build/libbk_$1.so" ;;
    *) return 1 ;; esac; }
TRUTH="$FINAL_WORK/truth-write-$N-$OPS-s$SEED.bin"  # the seed is in the name: another stream's answers cannot be read by mistake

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

[ "$(cat "$FINAL_WORK/BUILT" 2> /dev/null)" = "$TIERVEC_SHA" ] && [ -x "$D" ] || refuse "the final's work folder is not built at $TIERVEC_SHA"
built() { [ -s "$HERE/results/build/built.sha256" ] && sha256sum --quiet -c "$HERE/results/build/built.sha256" > /dev/null 2>&1; }
# picked.tsv is the final's pick, unchanged; settings.tsv is what runs here: the picked rows (Qdrant with tq8), and three rows with a build beam of 200
same_picks() { cmp -s picked.tsv "$FINAL_KIT/results/pick/picked.tsv"; }
SETTINGS="$(cut -f1 settings.tsv | tr '\n' ' ')"

one() { # table name n ops truth out extra... : one run of the row `name` of a settings table
    local table="$1" s="$2" n="$3" ops="$4" t="$5" o="$6" lib params w rc=0; shift 6
    lib="$(awk -F'\t' -v s="$s" '$1==s{print $2}' "$table")"; params="$(awk -F'\t' -v s="$s" '$1==s{print $3}' "$table")"
    [ -n "$lib" ] || { echo "no setting $s in $table" >&2; return 2; }
    w="$WORK/run/$OUT-$s"; rm -rf "${w:?}"; mkdir -p "$w"
    TMPDIR="$w" "$D" run --adapter "$(so_of "$lib")" --pool "$POOL" --queries "$QUERIES" --truth "$t" --n "$n" --ops "$ops" --seed "$SEED" --mix write --metric cos \
        --threads "$THREADS" --effort-grid "$EFFORT_GRID" --label "${LABEL:-$s}" --params "$params" --work "$w" --out "$o" "$@" >> "$R/console.txt" 2>&1 || rc=3
    rm -rf "${w:?}"; return "$rc"
}

timed() { # table name : one counted run, with the load of other programs beside it
    local table="$1" s="$2" a b q before mean spike mon rc=0
    [ ! -f "$R/RAN" ] || refuse "$OUT has a counted run already"
    [ -s "$TRUTH" ] || refuse "no truth file $TRUTH"
    built || refuse "the adapters are not those that build made: run OUT=build"
    same_picks || refuse "picked.tsv differs from $FINAL_KIT/results/pick/picked.tsv"
    [ -f "$HERE/results/smoke/PASS" ] || refuse "run OUT=smoke first: it has not passed"
    [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || refuse "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
    if [ -z "${KIT_ANY_CPUS:-}" ]; then
        [ -r /sys/devices/cpu_core/cpus ] || refuse "this host does not list its core types" 5
        cpu_list() { echo "$1" | awk -F, '{for(i=1;i<=NF;i++){n=split($i,a,"-"); for(c=a[1];c<=a[n];c++) print c}}'; }
        [ -z "$(grep -vxFf <(cpu_list "$(cat /sys/devices/cpu_core/cpus)") <(cpu_list "$allowed") || true)" ] || refuse "performance cores only, the claim has: $allowed" 5
    fi
    q="${HUMEM_HOST_CPU:-}"; [ "${q%.0}" = "$CLAIM_CPU" ] || refuse "the claim must be $CLAIM_CPU cpu, is ${HUMEM_HOST_CPU:-none}" 5
    exec 9> "$R/lock"; flock -n 9 || refuse "$OUT is running already"
    sha256sum "$D" "$(so_of "$(awk -F'\t' -v s="$s" '$1==s{print $2}' settings.tsv)")" >> "$R/env.txt"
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
    echo "result" > "$R/RAN"
}

case "$OUT" in
    build)
        exec 7> "$WORK/build.lock"; flock -n 7 || refuse "another build is going"
        rm -f "$R/built.sha256"
        [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC"
        git -C "$SRC" fetch -q origin
        git -C "$SRC" cat-file -e "$ADAPTER_SHA^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$ADAPTER_SHA" || fail "commit $ADAPTER_SHA is not on GitHub"
        if [ ! -d "$WORK/adapters-$ADAPTER_SHA" ]; then
            t="$WORK/adapters-$ADAPTER_SHA.new"; rm -rf "${t:?}"; mkdir -p "$t"
            git -C "$SRC" archive "$ADAPTER_SHA" research/752-core-bakeoff/adapters research/752-core-bakeoff/include | tar -x -C "$t" && mv "$t" "$WORK/adapters-$ADAPTER_SHA" || fail sources
        fi
        # the library is built from a copy of the sources, on this host (-march=native)
        if [ ! -f "$WORK/third/rabitq/COPIED" ]; then
            [ -f "$RABITQ_SRC/CMakeLists.txt" ] || refuse "no RaBitQ-Library sources in $RABITQ_SRC"
            rm -rf "${WORK:?}/third/rabitq"; mkdir -p "$WORK/third/rabitq"
            cp -a "$RABITQ_SRC" "$WORK/third/rabitq/src" && : > "$WORK/third/rabitq/COPIED" || fail "copy of the RaBitQ-Library sources"
        fi
        : > "$R/build.log"
        for l in $LIBRARIES; do
            case "$l" in
                qdrant | diskann3) (cd "$A/$l" && cargo build --release --locked) >> "$R/build.log" 2>&1 ;;  # its rust-toolchain.toml names the compiler
                rabitq) make -C "$A/$l" RABITQ_ROOT="$WORK/third/rabitq" >> "$R/build.log" 2>&1 ;;
                *) make -B -C "$A/$l" >> "$R/build.log" 2>&1 ;;
            esac || { tail -n 30 "$R/build.log"; fail "build of $l"; }
        done
        while IFS=$'\t' read -r s l params; do
            "$D" conformance --adapter "$(so_of "$l")" --work "$WORK/tmp" --params "$params" > "$R/conformance-$s.txt" 2>&1 || fail "conformance of $s"
        done < settings.tsv
        sha256sum "$D" $(for l in $LIBRARIES; do so_of "$l"; done) > "$R/built.sha256" || fail "checksums of the build"
        cat "$R/built.sha256" | tee -a "$R/console.txt" ;;
    smoke)
        built || refuse "run OUT=build first"
        rm -f "$R/PASS"; : > "$R/result.jsonl"; t="$WORK/tmp/truth-smoke.bin"
        "$D" gen --pool "$POOL" --queries "$QUERIES" --n "$SMOKE_N" --ops "$SMOKE_OPS" --mix write --metric cos --seed "$SEED" --out "$t" >> "$R/console.txt" 2>&1 || fail truth
        for s in $SETTINGS; do one settings.tsv "$s" "$SMOKE_N" "$SMOKE_OPS" "$t" "$R/result.jsonl" || fail "smoke $s"; done
        got=$(wc -l < "$R/result.jsonl"); [ "$got" = "$(echo $SETTINGS | wc -w)" ] || fail "smoke has $got rows"
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || fail "a deleted row came back" ;;
    summary)
        uv run --no-project python -I -B "$HERE/summary.py" "$HERE" "$TIERVEC_SHA" "$ADAPTER_SHA" > "$R/table.md.tmp" && mv "$R/table.md.tmp" "$R/table.md" || fail summary
        cat "$R/table.md" ;;
    *-r[1-3])
        s="${OUT%-r[1-3]}"; case " $SETTINGS " in *" $s "*) ;; *) refuse "unknown label $OUT" 2 ;; esac
        timed settings.tsv "$s" ;;
    *) echo "unknown OUT $OUT" >&2; exit 2 ;;
esac
[ "$OUT" != smoke ] || : > "$R/PASS"
echo "FINAL PASS $OUT" | tee -a "$R/console.txt"
