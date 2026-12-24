#!/usr/bin/env bash
# One clean comparison at 100,000 vectors, write stream and aging stream, every candidate (humemai/tiervec#752). The Worker starts it as
# `bash ./run_ab.sh` with OUT=<label>.
#   build              the driver and tiervec's adapter for each line of versions.tsv (DRIVER_SHA), the other five adapters (ADAPTERS_SHA), their conformance (untimed)
#   data               the pool file and query file of the main runs, and the checks that no other run uses them (untimed)
#   truth-dev          the exact answers of the settings step, on the development rows (untimed)
#   <setting>-write    one run of a setting of settings.tsv (any number for a library), on the development rows (the settings step)
#   pick               one setting of each library by the rule of the first round, pick.py (untimed)
#   truth, truth-aging the exact answers of the main streams on the new files (untimed)
#   smoke              every name on a small write stream and a small aging stream of the development rows (untimed)
#   order              prints the rounds of the main runs
#   <name>-write-<c>-r1..r5, <name>-aging-<c>-r1..r5
#                      a main run (timed). <name>: a version of versions.tsv or a library; <c>: core type of the claim, p or e
#   summary            one table for each test, host, and core type, and which names need r4 and r5
# Nothing is refused for other programs: load.tsv keeps what ran beside each run, env.txt the quota and the KIT_ overrides. A label with a counted
# run (RAN) made with the present pins is never run again. A run that was killed or stopped from outside writes no RAN: run the label again.
# A crash of the program is the library's result: it is counted and not repeated.
# Results: results/$OUT/{result.jsonl, console.txt, env.txt, load.tsv, LINE, HOST, RAN}. Exit: 0 ran, 2 usage, SHA256SUMS, or a bad list, 3 the
# program failed, 4 precondition (run it again), 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "bad label $OUT" >&2; exit 2; }
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
unset CARGO_TARGET_DIR
: "${WORK:?}" "${FINAL_WORK:?}"
R="$HERE/results/$OUT"; mkdir -p "$R"
refuse() { echo "CLEAN FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-4}"; }
fail() { refuse "$1" "${2:-3}"; }
mkdir -p "$WORK/tmp"
case "$(stat -f -c %T "$WORK")" in tmpfs | ramfs) refuse "WORK is in memory ($WORK): its files would count as memory of the runs" ;; esac
[ "$(realpath "$WORK")" != "$(realpath -m "$FINAL_WORK")" ] || refuse "WORK is the final's work folder: that one is only read"
export TMPDIR="$WORK/tmp"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
SRC="$WORK/src"
LIBRARIES="faiss qdrant diskann3 vsag rabitq"
TREE="$WORK/driver-$DRIVER_SHA"                      # the driver, the tiervec builds, and the streams of the main runs
FROZEN="$TREE/frozen/research/752-core-bakeoff"; D="$FROZEN/target/release/bakeoff"
ADAPTERS="$WORK/adapters-$DRIVER_SHA-$ADAPTERS_SHA"  # the five other adapters
tiervec_so() { echo "$TREE/versions/$1/research/752-core-bakeoff/adapters/tiervec/target/release/libbk_tiervec.so"; } # commit
library_so() { # library
    case "$1" in
        qdrant | diskann3) echo "$ADAPTERS/src/research/752-core-bakeoff/adapters/$1/target/release/libbk_$1.so" ;;
        rabitq) echo "$ADAPTERS/rabitq-build/libbk_rabitq.so" ;;
        *) echo "$ADAPTERS/src/research/752-core-bakeoff/adapters/$1/build/libbk_$1.so" ;;
    esac
}

# --- the names: versions.tsv, and the five libraries with their picked settings ---
declare -A KIND=() COMMIT=() PARAMS=() LINE=() SETTING=()
VERSIONS=()
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in '' | '#'*) continue ;; esac
    [[ "$line" != *$'\t\t'* ]] || refuse "versions.tsv: one tab between the columns: $line" 2
    IFS=$'\t' read -r name commit params _ <<< "$line"
    [[ "$name" =~ ^[a-z0-9]+$ ]] && [[ " $LIBRARIES summary pick order smoke truth build data " != *" $name "* ]] || refuse "versions.tsv: bad name '$name'" 2
    [[ "$commit" =~ ^[0-9a-f]{40}$ ]] || refuse "versions.tsv: $name: the commit is 40 hex digits" 2
    [[ "$params" == \{*\} ]] || refuse "versions.tsv: $name: the params are one JSON object" 2
    [ -z "${KIND[$name]:-}" ] || refuse "$name is listed twice" 2
    KIND[$name]=version; COMMIT[$name]="$commit"; PARAMS[$name]="$params"; VERSIONS+=("$name")
    LINE[$name]="$name $commit $params driver $DRIVER_SHA"
done < versions.tsv
[ "${#VERSIONS[@]}" -ge 1 ] && [ "${#VERSIONS[@]}" -le 6 ] || refuse "versions.tsv: 1 to 6 versions, found ${#VERSIONS[@]}" 2
while IFS=$'\t' read -r name lib params || [ -n "$name" ]; do # name<TAB>library<TAB>params, any number of lines for a library
    case "$name" in '' | '#'*) continue ;; esac
    [[ " $LIBRARIES " == *" $lib "* && "$name" =~ ^$lib-[a-z0-9]+$ && "$params" == \{*\} ]] || refuse "settings.tsv: bad line of '$name' (<library>-<id>, library, JSON, one tab between)" 2
    [ -z "${SETTING[$name]:-}" ] || refuse "settings.tsv: $name is there twice" 2
    SETTING[$name]="$params"
done < settings.tsv
setting_line() { echo "$1 ${SETTING[$1]} driver $DRIVER_SHA adapters $ADAPTERS_SHA"; } # setting
picked_is_current() { [ -s "$HERE/results/pick/picked.tsv" ] && [ "$(cat "$HERE/results/pick/PINS" 2> /dev/null)" = "$DRIVER_SHA $ADAPTERS_SHA" ]; }
if picked_is_current; then
    while IFS=$'\t' read -r name _ params; do
        KIND[$name]=library; PARAMS[$name]="$params"; LINE[$name]="$name $params driver $DRIVER_SHA adapters $ADAPTERS_SHA"
    done < "$HERE/results/pick/picked.tsv"
fi
NAMES=("${VERSIONS[@]}"); for l in $LIBRARIES; do NAMES+=("$l"); done
so_of() { if [ "${KIND[$1]:-library}" = version ]; then tiervec_so "${COMMIT[$1]}"; else library_so "$1"; fi; } # name or library

POOL_NEW="$WORK/data/pool.bin"; QUERIES_NEW="$WORK/data/query.bin"
TRUTH_DEV="$TREE/truth-dev-$TUNE_N-$TUNE_OPS-s$TUNE_SEED.bin"
TRUTH="$TREE/truth-write-$N-$WRITE_OPS-s$SEED.bin"
AGING_POOL="$TREE/aging-pool-$N-$AGING_OPS-s$SEED.bin"
TRUTH_AGING="$TREE/truth-aging-$N-$AGING_OPS-s$SEED-w$AGING_SETTLE_OPS.bin"

# --- the load of other programs: busy CPU time of the host minus the CPU time of this job's own control group ---
busy() { awk '/^cpu /{print $2+$3+$4+$7+$8+$9}' /proc/stat; }
own() { awk '$1=="usage_usec"{print $2}' "$cg/cpu.stat" 2> /dev/null || echo 0; }
snap() { echo "$(date +%s.%N) $(busy) $(own)"; }
other_cores() { # snapshot before, snapshot after
    awk -v a="$1" -v b="$2" -v hz="$(getconf CLK_TCK)" 'BEGIN{split(a,x," "); split(b,y," "); t=y[1]-x[1]; if(t<=0)t=1; o=((y[2]-x[2])/hz-(y[3]-x[3])/1e6)/t; printf "%.2f\n", o<0?0:o}'
}
watch_load() { # one line a minute, and one for the rest at the end (also for a run shorter than a minute): seconds, other cores, loadavg
    local a b s start n=0; a="$(snap)"; start="${a%%.*}"
    window() { b="$(snap)"; s=$((${b%%.*} - start)); echo -e "$s\t$(other_cores "$a" "$b")\t$(cut -d' ' -f1-3 /proc/loadavg)"; a="$b"; n=$((n + 1)); }
    trap 'kill "${nap:-}" 2> /dev/null || true; b="$(snap)"; [ "$n" -gt 0 ] && [ $((${b%%.*} - ${a%%.*})) -lt 20 ] || window; exit 0' TERM
    while :; do sleep 60 & nap=$!; wait "$nap"; window; done
}

run_one() { # name params threads seed mix n ops pool queries truth out extra... : one run; the label in the result line is $LABEL
    local s="$1" params="$2" threads="$3" seed="$4" mix="$5" n="$6" ops="$7" p="$8" qf="$9" t="${10}" o="${11}" w rc=0; shift 11
    w="$WORK/run/$OUT-$s"; rm -rf "${w:?}"; mkdir -p "$w"
    TMPDIR="$w" "$D" run --adapter "$(so_of "$s")" --pool "$p" --queries "$qf" --truth "$t" --n "$n" --ops "$ops" --seed "$seed" --mix "$mix" --metric cos \
        --threads "$threads" --effort-grid "$EFFORT_GRID" --label "${LABEL:-$s}" --params "$params" --work "$w" --out "$o" "$@" >> "$R/console.txt" 2>&1 || rc=$?
    rm -rf "${w:?}"; return "$rc"
}
deleted_back() { grep -q '"violations_deleted_returned":[1-9]' "$1"; }
claim() { # cpu core(p|e) : the claim of every timed run is the same but for this
    [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || refuse "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
    local q="${HUMEM_HOST_CPU:-}" type_file=/sys/devices/cpu_core/cpus stray max
    [ "${q%.0}" = "$1" ] || refuse "the claim must be $1 cpu, is ${HUMEM_HOST_CPU:-none}" 5
    CORE="$2"
    max="$(cat "$cg/memory.max" 2> /dev/null || echo unknown)"
    if [ -z "${KIT_ANY_MEM:-}" ]; then
        awk -v a="${HUMEM_HOST_MEMORY_GB:-0}" -v b="$MEM_GB" 'BEGIN{exit !(a+0==b+0)}' || refuse "the claim must have memory_gb $MEM_GB, has ${HUMEM_HOST_MEMORY_GB:-none}" 5
        awk -v a="${HUMEM_HOST_EXPECT_GB:-0}" -v b="$EXPECT_GB" 'BEGIN{exit !(a+0==b+0)}' || refuse "the claim must have expect_gb $EXPECT_GB, has ${HUMEM_HOST_EXPECT_GB:-none}" 5
        [ "$max" = "$(awk -v g="$MEM_GB" 'BEGIN{printf "%.0f", g*1024*1024*1024}')" ] || refuse "the control group's memory.max is $max, not the $MEM_GB GiB of config.env" 5
    fi
    [ -z "${KIT_ANY_CPUS:-}" ] || return 0
    [ "$2" = p ] || type_file=/sys/devices/cpu_atom/cpus
    [ -r "$type_file" ] || refuse "this host does not list its core types ($type_file)" 5
    cpu_list() { echo "$1" | awk -F, '{for(i=1;i<=NF;i++){n=split($i,a,"-"); for(c=a[1];c<=a[n];c++) print c}}'; }
    stray="$(grep -vxFf <(cpu_list "$(cat "$type_file")") <(cpu_list "$allowed") || true)"
    [ -z "$stray" ] || refuse "the claim has cpus of another core type than $2: $allowed" 5
}
timed() { # line name params threads seed mix n ops pool queries truth : a counted run with the load beside it
    local line="$1" s="$2" rc=0 a b mon; shift
    [ ! -f "$R/RAN" ] || [ "$(cat "$R/LINE")" != "$line" ] || refuse "$OUT has a counted run already"
    exec 9> "$R/lock"; flock -n 9 || refuse "$OUT is running already"
    rm -f "${R:?}/RAN"
    [ ! -f "$R/env.txt" ] || cat "$R/env.txt" >> "$R/attempts.log"
    { date -Is; hostname; echo "label $OUT driver $DRIVER_SHA adapters $ADAPTERS_SHA quota ${HUMEM_HOST_CPU:-none} cpus $allowed"; echo "line $line"
      echo "resources: cpu ${HUMEM_HOST_CPU:-none}, core type $CORE, cpu.max $(cat "$cg/cpu.max" 2> /dev/null || echo unknown), memory.max $(cat "$cg/memory.max" 2> /dev/null || echo unknown), memory_gb ${HUMEM_HOST_MEMORY_GB:-none}, expect_gb ${HUMEM_HOST_EXPECT_GB:-none}, threads $3, WORK $WORK on device $(stat -c %d "$WORK")"
      echo "KIT overrides: $(env | grep '^KIT_' | sort | tr '\n' ' ')"; cat /proc/loadavg
      grep -E 'MemTotal|MemAvailable' /proc/meminfo; sha256sum "$D" "$(so_of "$s")"; } > "$R/env.txt"
    echo "$line" > "$R/LINE"; echo "$HOST_LABEL" > "$R/HOST"; : > "$R/result.jsonl"
    watch_load > "$R/load.tsv" 9>&- & mon=$!
    held() { echo "quota $1: $(grep -E '^(nr_periods|nr_throttled|throttled_usec) ' "$cg/cpu.stat" 2> /dev/null | tr '\n' ' ')" >> "$R/env.txt"; }
    held "before the run"; a="$(snap)"
    LABEL="$OUT" run_one "$@" "$R/result.jsonl" --cpus "$allowed" "${EXTRA[@]}" 9>&- || rc=$?
    b="$(snap)"; held "after the run"; kill "$mon" 2> /dev/null || true; wait "$mon" 2> /dev/null || true
    echo "other cores during the run: mean $(other_cores "$a" "$b"), loadavg after $(cat /proc/loadavg)" >> "$R/env.txt"
    echo "driver exit $rc; memory.events: $(tr '\n' ' ' < "$cg/memory.events" 2> /dev/null)" >> "$R/env.txt"
    case "$rc" in 129 | 130 | 137 | 143) fail "$s: killed from outside (a stop, or the claim's memory): not counted, run it again" 4 ;; esac
    if [ "$rc" != 0 ] || [ "$(wc -l < "$R/result.jsonl")" != 1 ]; then echo "program failed" > "$R/RAN"; fail "$s: no result row (exit $rc)"; fi
    ! deleted_back "$R/result.jsonl" || { echo "a deleted row came back" > "$R/RAN"; fail "$s: a deleted row came back"; }
    echo "result" > "$R/RAN"
}
gen() { # pool queries n ops mix seed out extra...
    local p="$1" qf="$2" n="$3" ops="$4" mix="$5" seed="$6" o="$7"; shift 7
    "$D" gen --pool "$p" --queries "$qf" --n "$n" --ops "$ops" --mix "$mix" --metric cos --seed "$seed" --out "$o.tmp" "$@" >> "$R/console.txt" 2>&1 && mv "$o.tmp" "$o"
}
aging_pool() { # source n ops seed settle out
    "$D" aging-pool --pool "$1" --out "$6.tmp" --n "$2" --ops "$3" --seed "$4" --settle-ops "$5" >> "$R/console.txt" 2>&1 && mv "$6.tmp" "$6"
}
main_runs() { compgen -G "$HERE/results/*-r[1-5]/RAN" > /dev/null; }

EXTRA=()
case "$OUT" in
    build)
        exec 9> "$WORK/build.lock"; flock -n 9 || refuse "another build is going"
        export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" JOBS="${JOBS:-4}"
        [[ "$DRIVER_SHA" =~ ^[0-9a-f]{40}$ && "$ADAPTERS_SHA" =~ ^[0-9a-f]{40}$ ]] || refuse "DRIVER_SHA and ADAPTERS_SHA are 40 hex digits" 2
        [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC" || refuse "cannot clone $REPO"
        git -C "$SRC" fetch -q origin || refuse "cannot fetch from $REPO"
        have() { git -C "$SRC" cat-file -e "$1^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$1" || fail "commit $1 is not on GitHub"; }
        crate() { (cd "$1" && cargo build --release --locked) >> "$R/build.log" 2>&1; } # from the crate's folder: its rust-toolchain.toml names the compiler
        conform() { "$D" conformance --adapter "$1" --work "$WORK/tmp" --params "$3" > "$R/conformance-$2.txt" 2>&1 || fail "conformance of $2"; } # so name params
        unpack() { # folder commit:path... : moved into place when complete
            local to="$1" x; shift
            [ -d "$to" ] && return 0
            rm -rf "${to:?}.new"; mkdir -p "$to.new"
            for x in "$@"; do have "${x%%:*}"; git -C "$SRC" archive "${x%%:*}" "${x#*:}" | tar -x -C "$to.new" || fail "sources $x"; done
            mv "$to.new" "$to"
        }
        mkdir -p "$TREE/versions"
        unpack "$TREE/frozen" "$DRIVER_SHA:research"
        crate "$FROZEN" || { tail -n 30 "$R/build.log"; fail "build of the driver"; }
        for s in "${VERSIONS[@]}"; do
            c="${COMMIT[$s]}"; v="$TREE/versions/$c"; [ ! -f "$v/BUILT" ] || continue
            # the adapter of DRIVER_SHA beside rust/ of the version's commit
            unpack "$v" "$c:rust" "$DRIVER_SHA:research/752-core-bakeoff/adapters" "$DRIVER_SHA:research/752-core-bakeoff/include"
            TIERVEC_COMMIT="$c" crate "$v/research/752-core-bakeoff/adapters/tiervec" || { tail -n 30 "$R/build.log"; fail "build of $s ($c)"; }
            conform "$(tiervec_so "$c")" "$s" '{}'; : > "$v/BUILT"
        done
        have "$ADAPTERS_SHA"
        git -C "$SRC" diff --quiet "$DRIVER_SHA" "$ADAPTERS_SHA" -- research/752-core-bakeoff/include || refuse "the adapter interface differs between DRIVER_SHA and ADAPTERS_SHA"
        a=research/752-core-bakeoff
        unpack "$ADAPTERS/src" "$ADAPTERS_SHA:$a/adapters" "$ADAPTERS_SHA:$a/include"
        for l in $LIBRARIES; do
            [ ! -f "$ADAPTERS/$l.BUILT" ] || continue
            dir="$ADAPTERS/src/$a/adapters/$l"
            case "$l" in
                qdrant | diskann3) crate "$dir" ;;
                faiss) make -B -C "$dir" FAISS_ROOT="${KIT_FAISS_ROOT:-$FINAL_WORK/third/faiss}" >> "$R/build.log" 2>&1 ;;
                vsag) make -B -C "$dir" VSAG_ROOT="${KIT_VSAG_ROOT:-$FINAL_WORK/third/vsag}" >> "$R/build.log" 2>&1 ;;
                rabitq) # the library is built from a copy of its sources, on this host (-march=native): nothing is written under FINAL_WORK
                    if [ ! -f "$WORK/third/rabitq/COPIED" ]; then
                        from="${KIT_RABITQ_SRC:-$FINAL_WORK/third/rabitq/src}"
                        [ -f "$from/CMakeLists.txt" ] || refuse "no RaBitQ-Library sources in $from"
                        rm -rf "${WORK:?}/third/rabitq"; mkdir -p "$WORK/third/rabitq"
                        cp -a "$from" "$WORK/third/rabitq/src" && : > "$WORK/third/rabitq/COPIED" || fail "copy of the RaBitQ-Library sources"
                    fi
                    make -C "$dir" RABITQ_ROOT="$WORK/third/rabitq" BUILD="$ADAPTERS/rabitq-build" >> "$R/build.log" 2>&1 ;;
            esac || { tail -n 30 "$R/build.log"; fail "build of $l"; }
            params='{}'; [ "$l" != faiss ] || params='{"index":"hnswsq","rerank_k":2000}'
            conform "$(library_so "$l")" "$l" "$params"
            : > "$ADAPTERS/$l.BUILT"
        done
        for s in "${NAMES[@]}"; do echo "$s $(sha256sum < "$(so_of "$s")" | cut -c1-16) $(so_of "$s")"; done | tee -a "$R/console.txt" ;;
    data)
        ! main_runs || refuse "main runs exist: the data does not change under them"
        mkdir -p "$WORK/data"; rm -f "${TRUTH:?}" "${TRUTH_AGING:?}" "${AGING_POOL:?}"
        uv run --no-project python -I -B "$HERE/data.py" --pool "$POOL_SOURCE" --queries "$QUERIES_SOURCE" --start "$NEW_START" --rows "$NEW_ROWS" \
            --used "$USED_RANGES" --out-pool "$POOL_NEW" --out-queries "$QUERIES_NEW" 2>&1 | tee -a "$R/console.txt" || fail data ;;
    truth-dev)
        [ -x "$D" ] || refuse "run OUT=build first"
        gen "$POOL_DEV" "$QUERIES_SOURCE" "$TUNE_N" "$TUNE_OPS" write "$TUNE_SEED" "$TRUTH_DEV" || fail truth ;;
    truth)
        [ -x "$D" ] && [ -s "$POOL_NEW" ] && [ -s "$QUERIES_NEW" ] || refuse "run OUT=build and OUT=data first"
        gen "$POOL_NEW" "$QUERIES_NEW" "$N" "$WRITE_OPS" write "$SEED" "$TRUTH" || fail truth ;;
    truth-aging)
        [ -x "$D" ] && [ -s "$POOL_NEW" ] && [ -s "$QUERIES_NEW" ] || refuse "run OUT=build and OUT=data first"
        aging_pool "$POOL_NEW" "$N" "$AGING_OPS" "$SEED" "$AGING_SETTLE_OPS" "$AGING_POOL" || fail "aging pool"
        gen "$AGING_POOL" "$QUERIES_NEW" "$N" "$AGING_OPS" aging "$SEED" "$TRUTH_AGING" --settle-ops "$AGING_SETTLE_OPS" || fail "truth of the aging stream" ;;
    *-write)
        s="${OUT%-write}"; l="${s%%-*}"
        [ -n "${SETTING[$s]:-}" ] || refuse "no setting $s in settings.tsv" 2
        [ -f "$ADAPTERS/$l.BUILT" ] || refuse "$l is not built: run OUT=build"
        [ -s "$TRUTH_DEV" ] || refuse "run OUT=truth-dev first"
        claim "$TUNE_CPU" p
        timed "$(setting_line "$s")" "$l" "${SETTING[$s]}" "$TUNE_THREADS" "$TUNE_SEED" write "$TUNE_N" "$TUNE_OPS" "$POOL_DEV" "$QUERIES_SOURCE" "$TRUTH_DEV" ;;
    pick)
        ! { main_runs && picked_is_current; } || refuse "main runs exist: the picked settings do not move"
        for s in "${!SETTING[@]}"; do
            d="$HERE/results/$s-write"
            [ -f "$d/RAN" ] && [ "$(cat "$d/LINE")" = "$(setting_line "$s")" ] || refuse "$s-write has no run with the present pins"
        done
        uv run --no-project python -I -B "$HERE/pick.py" --settings settings.tsv --results "$HERE/results" --out "$R/picked.tsv" 2>&1 | tee -a "$R/console.txt" || fail pick
        [ "$(wc -l < "$R/picked.tsv")" = 5 ] || fail "picked.tsv does not have 5 lines"
        echo "$DRIVER_SHA $ADAPTERS_SHA" > "$R/PINS"; cat "$R/picked.tsv" ;;
    smoke)
        [ -x "$D" ] || refuse "run OUT=build first"
        picked_is_current || refuse "run OUT=pick first"
        t="$WORK/tmp/truth-smoke.bin"; p="$WORK/tmp/aging-pool-smoke.bin"; ta="$WORK/tmp/truth-smoke-aging.bin"
        gen "$POOL_DEV" "$QUERIES_SOURCE" "$SMOKE_N" "$SMOKE_OPS" write "$TUNE_SEED" "$t" || fail truth
        aging_pool "$POOL_DEV" "$SMOKE_N" "$SMOKE_AGING_OPS" "$TUNE_SEED" "$SMOKE_SETTLE_OPS" "$p" || fail "aging pool"
        gen "$p" "$QUERIES_SOURCE" "$SMOKE_N" "$SMOKE_AGING_OPS" aging "$TUNE_SEED" "$ta" --settle-ops "$SMOKE_SETTLE_OPS" || fail "truth of the aging stream"
        bad=()
        for s in "${NAMES[@]}"; do
            [ "$(cat "$R/$s.pass" 2> /dev/null)" != "${LINE[$s]}" ] || continue
            [ -s "$(so_of "$s")" ] || { bad+=("$s"); continue; }
            rm -f "${R:?}/${s:?}.pass" "${R:?}/${s:?}.jsonl"
            run_one "$s" "${PARAMS[$s]}" "$THREADS" "$TUNE_SEED" write "$SMOKE_N" "$SMOKE_OPS" "$POOL_DEV" "$QUERIES_SOURCE" "$t" "$R/$s.jsonl" &&
                run_one "$s" "${PARAMS[$s]}" "$THREADS" "$TUNE_SEED" aging "$SMOKE_N" "$SMOKE_AGING_OPS" "$p" "$QUERIES_SOURCE" "$ta" "$R/$s.jsonl" --settle-ops "$SMOKE_SETTLE_OPS" &&
                [ "$(wc -l < "$R/$s.jsonl")" = 2 ] && ! deleted_back "$R/$s.jsonl" || { bad+=("$s"); continue; }
            echo "${LINE[$s]}" > "$R/$s.pass"
        done
        [ "${#bad[@]}" = 0 ] || fail "smoke failed: ${bad[*]}" ;;
    order)
        for t in "4 write p" "6 aging e"; do
            read -r lanes test core <<< "$t"
            uv run --no-project python -I -B "$HERE/order.py" "$lanes" "$test" "$core" "${NAMES[@]}" || fail order
        done | tee "$R/order.txt" ;;
    summary)
        picked_is_current || refuse "run OUT=pick first"
        for s in "${NAMES[@]}"; do printf '%s\t%s\n' "$s" "${LINE[$s]}"; done > "$R/names.tsv"
        uv run --no-project python -I -B "$HERE/summary.py" "$HERE" "$R/names.tsv" "$DRIVER_SHA" "$ADAPTERS_SHA" > "$R/table.md.tmp" &&
            mv "$R/table.md.tmp" "$R/table.md" || fail summary
        cat "$R/table.md" ;;
    *)
        [[ "$OUT" =~ ^([a-z0-9]+)-(write|aging)-([pe])-r[1-5]$ ]] || refuse "unknown label $OUT" 2
        s="${BASH_REMATCH[1]}"; mix="${BASH_REMATCH[2]}"; core="${BASH_REMATCH[3]}"
        picked_is_current || refuse "run OUT=pick first"
        [ -n "${KIND[$s]:-}" ] || refuse "no name $s" 2
        [ "$(cat "$HERE/results/smoke/$s.pass" 2> /dev/null)" = "${LINE[$s]}" ] || refuse "run OUT=smoke first: $s has not passed with this line"
        if [ "$mix" = write ]; then
            ops="$WRITE_OPS"; p="$POOL_NEW"; t="$TRUTH"
        else
            ops="$AGING_OPS"; p="$AGING_POOL"; t="$TRUTH_AGING"; EXTRA=(--settle-ops "$AGING_SETTLE_OPS")
        fi
        [ -s "$t" ] && [ -s "$p" ] && [ -s "$QUERIES_NEW" ] || refuse "no truth file: run OUT=truth or OUT=truth-aging"
        claim "$CLAIM_CPU" "$core"
        timed "${LINE[$s]}" "$s" "${PARAMS[$s]}" "$THREADS" "$SEED" "$mix" "$N" "$ops" "$p" "$QUERIES_NEW" "$t" ;;
esac
echo "CLEAN PASS $OUT" | tee -a "$R/console.txt"
