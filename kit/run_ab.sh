#!/usr/bin/env bash
# One run of the benchmark: `OUT=<label> bash run_ab.sh`. <size>: 100k or 1m.
#   build                  clones COMMIT, builds the driver and every adapter of settings.tsv, runs their conformance check, writes machine facts (untimed)
#   data                   checks the vector files (untimed)
#   truth-<size>           the aging pool and the exact answers of both streams (untimed)
#   smoke                  every library on a small write stream and a small aging stream (untimed)
#   keep-<size>            reads the rows of a size into memory and keeps them there; start it before the runs of that size (untimed)
#   <library>-<size>-<write|aging>-r<1..5>   one timed run
#   order                  prints the runs in the order to start them
#   summary                writes the tables from the results
# Results: results/<label>/{result.jsonl, console.txt, env.txt, load.tsv, LINE, RAN}. Exit: 0 ran, 2 usage, SHA256SUMS, or a bad list, 3 the program failed,
# 4 precondition (run it again), 5 cpus or memory limit. A label with a counted run (RAN) of the same line is never run again; a run that was stopped from
# outside writes no RAN. A crash, a kill by the memory limit, or a returned deleted row is the library's result: it is counted.
# shellcheck disable=SC2154 # names with a lower-case part (N_100k, ...) come from config.env
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "bad label $OUT" >&2; exit 2; }
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: run sums.sh before the first run, never after" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
unset CARGO_TARGET_DIR
R="$HERE/results/$OUT"; mkdir -p "$R"
refuse() { echo "KIT FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-4}"; }
fail() { refuse "$1" "${2:-3}"; }
mkdir -p "$WORK/tmp"
case "$(stat -f -c %T "$WORK")" in tmpfs | ramfs) refuse "WORK is in memory ($WORK): its files would count as memory of the runs" ;; esac
export TMPDIR="$WORK/tmp"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
[ -z "${KIT_SRC:-}" ] || COMMIT=local # a local tree has its own build and truth folders
[[ "$COMMIT" == local || "$COMMIT" =~ ^[0-9a-f]{40}$ ]] || refuse "config.env: COMMIT is not set (or set KIT_SRC)" 2
BUILD="$WORK/build-$COMMIT"; SRC="${KIT_SRC:-$BUILD/src}"
D="$BUILD/target/streaming-bench/release/streaming-bench"
# the exact answers are named after the sources that decide their bytes (written by build), so a new commit that changes only adapters keeps them
TRUTHS="$WORK/truth-$(cat "$BUILD/truth-key" 2> /dev/null || echo unbuilt)"

# --- the libraries: settings.tsv (KIT_SETTINGS names another file, for a trial; env.txt records it) ---
declare -A ADAPTER=() PARAMS=() THREADS_OF=() SO_OF=() GRID_OF=() HEAP_OF=()
NAME='[a-z0-9]+(-[a-z0-9]+)*'
LIBS=()
while IFS=$'\t' read -r lib adapter params flags || [ -n "$lib" ]; do
    case "$lib" in '' | '#'*) continue ;; esac
    [[ "$lib" =~ ^$NAME$ && "$adapter" =~ ^$NAME$ && ( "$params" == TODO || "$params" == \{*\} ) ]] || refuse "settings: bad line of '$lib' (library, adapter, JSON; one tab between)" 2
    [ -z "${ADAPTER[$lib]:-}" ] || refuse "settings: $lib is there twice" 2
    [[ ",${flags:-}," != *,so=* ]] || { t="${flags##*so=}"; SO_OF[$adapter]="${t%%,*}"; }
    GRID_OF[$lib]="$EFFORT_GRID"; [[ ",${flags:-}," != *,grid=* ]] || { t="${flags##*grid=}"; t="${t%%,*}"; GRID_OF[$lib]="${t//:/,}"; }
    if [[ ",${flags:-}," == *,heap=* ]]; then t="${flags##*heap=}"; HEAP_OF[$lib]="${t%%,*}"; [[ "${HEAP_OF[$lib]}" =~ ^[0-9]+:[0-9]+$ ]] || refuse "settings: $lib: heap=<MB at 100k>:<MB at 1m>" 2; fi
    [[ "$params" != *HEAP_MB* || -n "${HEAP_OF[$lib]:-}" ]] || refuse "settings: $lib has HEAP_MB and no heap flag" 2
    LIBS+=("$lib"); ADAPTER[$lib]="$adapter"; PARAMS[$lib]="$params"; THREADS_OF[$lib]="$THREADS"; [[ ",${flags:-}," != *,threads=* ]] || { t="${flags##*threads=}"; THREADS_OF[$lib]="${t%%,*}"; }
done < "${KIT_SETTINGS:-settings.tsv}"
[ "${#LIBS[@]}" -ge 1 ] || refuse "settings: no library" 2
filled() { [ "${PARAMS[$1]}" != TODO ] || refuse "settings: $1 is not filled in" 2; }
so_of() { # adapter folder
    case "$1" in
        fake) echo "$BUILD/fake/libbk_fake.so" ;;
        *) if [ -f "$SRC/adapters/$1/Cargo.toml" ]; then echo "$BUILD/target/$1/release/libbk_${1//-/_}.so"; else echo "$SRC/adapters/$1/build/${SO_OF[$1]:-libbk_$1.so}"; fi ;;
    esac
}

SIZE=100k # until a size is chosen (the smoke)
params_of() { # library : with its Java heap of the size filled in
    local h="${HEAP_OF[$1]:-}"
    if [ "$SIZE" = 1m ]; then h="${h##*:}"; else h="${h%%:*}"; fi
    echo "${PARAMS[$1]//HEAP_MB/$h}"
}
size_vars() { # size
    [[ " $SIZES " == *" $1 "* ]] || refuse "no size $1" 2
    local v
    SIZE="$1"
    v="N_$1"; N="${!v}"; v="WRITE_OPS_$1"; WRITE_OPS="${!v}"; v="AGING_OPS_$1"; AGING_OPS="${!v}"; v="SETTLE_$1"; SETTLE="${!v}"
    local key; key="$(echo "$POOL_SOURCE $QUERIES_SOURCE $NEW_START $NEW_ROWS $SCORED_FIRST $SCORED $EFFORT_FIRST $EFFORT $SEED" | sha256sum | cut -c1-8)"
    TRUTH_WRITE="$TRUTHS/write-$N-${WRITE_OPS:-default}-$key.bin"
    AGING_POOL="$TRUTHS/aging-pool-$N-$AGING_OPS-w$SETTLE-$key.bin"
    TRUTH_AGING="$TRUTHS/aging-$N-$AGING_OPS-w$SETTLE-$key.bin"
}
RANGES=(--first-scored-query "$SCORED_FIRST" --scored-queries "$SCORED" --first-tune-query "$EFFORT_FIRST" --tune-queries "$EFFORT")
truth_rows() { head -c 2000 "$1" | grep -ao '"rows":[0-9]*' | cut -d: -f2; }
warmth() { uv run --no-project python -I -B "$HERE/warm.py" "$@"; }
gen() { # pool n ops mix out extra... : the truth file and, beside it, the answers of the effort queries (<file>.tune); the truth file is moved last
    local p="$1" n="$2" ops="$3" mix="$4" o="$5"; shift 5
    [ -s "$o" ] && return 0
    "$D" gen --pool "$p" --queries "$QUERIES_SOURCE" --n "$n" ${ops:+--ops "$ops"} --mix "$mix" --metric cos --seed "$SEED" --out "$o.tmp" "$@" >> "$R/console.txt" 2>&1 &&
        mv "$o.tmp.tune" "$o.tune" && mv "$o.tmp" "$o"
}
aging_pool() { # source n ops settle out extra...
    local src="$1" n="$2" ops="$3" settle="$4" o="$5"; shift 5
    [ -s "$o" ] && return 0
    "$D" aging-pool --pool "$src" --out "$o.tmp" --n "$n" --ops "$ops" --seed "$SEED" --settle-ops "$settle" "$@" >> "$R/console.txt" 2>&1 && mv "$o.tmp" "$o"
}
run_one() { # library rate mix n ops pool truth out extra... : one run
    local l="$1" rate="$2" mix="$3" n="$4" ops="$5" p="$6" t="$7" o="$8" w rc=0; shift 8
    w="$WORK/run/$OUT-$l"; rm -rf "${w:?}"; mkdir -p "$w"
    TMPDIR="$w" "$D" run --adapter "$(so_of "${ADAPTER[$l]}")" --pool "$p" --queries "$QUERIES_SOURCE" --truth "$t" --n "$n" ${ops:+--ops "$ops"} --seed "$SEED" --mix "$mix" \
        --metric cos --rate "$rate" --threads "${THREADS_OF[$l]}" --effort-grid "${GRID_OF[$l]}" --label "$OUT" --params "$(params_of "$l")" --work "$w" --out "$o" \
        "${RANGES[@]}" "$@" >> "$R/console.txt" 2>&1 || rc=$?
    rm -rf "${w:?}"; return "$rc"
}
deleted_back() { grep -q '"violations_deleted_returned":[1-9]' "$1"; }

# a library may be measured only when the very file that build checked (conformance, CPU level) is the one that runs
passed() { # library : both files must be there, or two empty texts would be equal
    local so; so="$(so_of "${ADAPTER[$1]}")"
    [ -s "$BUILD/passed/$1" ] && [ -s "$so" ] && [ "$(cat "$BUILD/passed/$1")" = "$(sha256sum < "$so")" ]
}

# --- the claim: the job's control group must limit it to CLAIM_CPU cpus and the memory of its size and test (README: how to start a run) ---
claim() { # memory_gb core(p|e|empty)
    local max type_file stray
    max="$(cat "$cg/memory.max" 2> /dev/null || echo unknown)"
    if [ -z "${KIT_ANY_CPUS:-}" ]; then
        awk -v c="$CLAIM_CPU" '{exit !($1 != "max" && $1 == c * $2)}' "$cg/cpu.max" 2> /dev/null || refuse "the control group's cpu.max is $(cat "$cg/cpu.max" 2> /dev/null || echo unknown), not a limit of $CLAIM_CPU cpus" 5
    fi
    if [ -z "${KIT_ANY_MEM:-}" ]; then
        [ "$max" = "$(awk -v g="$1" 'BEGIN{printf "%.0f", g*1024*1024*1024}')" ] || refuse "the control group's memory.max is $max, not $1 GiB" 5
        # with swap, a library over its memory limit would be swapped and timed instead of killed
        [ "$(awk '/^SwapTotal:/{print $2}' /proc/meminfo)" = 0 ] || [ "$(cat "$cg/memory.swap.max" 2> /dev/null)" = 0 ] ||
            refuse "the machine has swap and the control group's memory.swap.max is not 0" 5
    fi
    if [ -n "${KIT_ANY_CPUS:-}" ] || [ -z "$2" ]; then return 0; fi
    type_file=/sys/devices/cpu_core/cpus; [ "$2" = p ] || type_file=/sys/devices/cpu_atom/cpus
    [ -r "$type_file" ] || refuse "this machine does not list its core kinds ($type_file): set CORE_write and CORE_aging empty" 5
    cpu_list() { echo "$1" | awk -F, '{for(i=1;i<=NF;i++){n=split($i,a,"-"); for(c=a[1];c<=a[n];c++) print c}}'; }
    stray="$(grep -vxFf <(cpu_list "$(cat "$type_file")") <(cpu_list "$allowed") || true)"
    [ -z "$stray" ] || refuse "the run has cpus of another core kind than $2: $allowed" 5
}
busy() { awk '/^cpu /{print $2+$3+$4+$7+$8+$9}' /proc/stat; }
own() { awk '$1=="usage_usec"{print $2}' "$cg/cpu.stat" 2> /dev/null || echo 0; }
snap() { echo "$(date +%s.%N) $(busy) $(own)"; }
other_cores() { awk -v a="$1" -v b="$2" -v hz="$(getconf CLK_TCK)" 'BEGIN{split(a,x," "); split(b,y," "); t=y[1]-x[1]; if(t<=0)t=1; o=((y[2]-x[2])/hz-(y[3]-x[3])/1e6)/t; printf "%.2f\n", o<0?0:o}'; }
watch_load() { # one line a minute: seconds, cores busy with other work, loadavg
    local a b start; a="$(snap)"; start="${a%%.*}"
    trap 'kill "${nap:-}" 2> /dev/null || true; exit 0' TERM
    while :; do sleep 60 & nap=$!; wait "$nap"; b="$(snap)"; echo -e "$((${b%%.*} - start))\t$(other_cores "$a" "$b")\t$(cut -d' ' -f1-3 /proc/loadavg)"; a="$b"; done
}

timed() { # line library mix n ops pool truth span : a counted run
    local line="$1" l="$2" mix="$3" span="$8" rc=0 a b mon from=()
    [ "$mix" != write ] || from=(--first-row "$NEW_START") # the aging pool starts at its own row 0
    [ ! -f "$R/RAN" ] || [ "$(cat "$R/LINE")" != "$line" ] || grep -q 'KIT_ANY_' "$R/env.txt" || refuse "$OUT has a counted run already"
    exec 9> "$R/lock"; flock -n 9 || refuse "$OUT is running already"
    local heat_file="${KIT_HEAT_FILE:-/sys/devices/system/cpu/cpu0/thermal_throttle/package_throttle_total_time_ms}"
    heat() { local v; v="$(cat "$heat_file" 2> /dev/null)" && [[ "$v" =~ ^[0-9]+$ ]] && printf '%s\t%s\n' "$(date +%s.%N)" "$v"; }
    if [ -z "${KIT_ANY_HEAT:-}" ]; then heat > /dev/null || refuse "cannot read the heat counter $heat_file (KIT_ANY_HEAT=1 runs without the heat check)"; fi
    if [ -f "$R/RAN" ]; then # made with another line: kept beside the results that are read
        local old f; old="$HERE/results/old/$OUT-$(sha256sum < "$R/LINE" | cut -c1-8)"; mkdir -p "$old"
        for f in result.jsonl env.txt load.tsv LINE RAN; do [ ! -f "$R/$f" ] || mv "$R/$f" "$old/$f"; done
    fi
    # no deep sleep of the cores while the run is timed: the request holds as long as the file is open
    local sleep_held="not held by the kit (/dev/cpu_dma_latency is not writable)"
    if [ -w /dev/cpu_dma_latency ] && exec 8> /dev/cpu_dma_latency; then printf '0000000a' >&8; sleep_held="wake-up latency held at 10 us"; fi
    { date -Is; echo "label $OUT commit $COMMIT cpus $allowed"; echo "line $line"; echo "light sleep: $sleep_held"
      echo "cpu.max $(cat "$cg/cpu.max" 2> /dev/null || echo unknown), memory.max $(cat "$cg/memory.max" 2> /dev/null || echo unknown)"
      echo "KIT overrides: $(env | grep -o '^KIT_[A-Za-z0-9_]*' | sort | tr '\n' ' ')"; cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo
      sha256sum < "$D"; sha256sum < "$(so_of "${ADAPTER[$l]}")"; } > "$R/env.txt"
    echo "$line" > "$R/LINE"; : > "$R/result.jsonl"
    watch_load > "$R/load.tsv" 8>&- 9>&- & mon=$!
    a="$(snap)"; heat > "$R/heat.tsv" || :
    (while sleep 5; do heat || :; done) >> "$R/heat.tsv" 8>&- 9>&- & local heat_watch=$!
    events() { awk -v k="$1" '$1==k{n=$2} END{print n+0}' "$cg/memory.events" 2> /dev/null || echo 0; }
    local oom kills said; oom="$(events oom)"; kills="$(events oom_kill)"; said=$(stat -c %s "$R/console.txt" 2> /dev/null || echo 0)
    # after an out-of-memory kill a service manager may stop the whole job: caught, so that the run is still recorded
    trap : TERM
    run_one "$l" "$RATE" "$mix" "$4" "$5" "$6" "$7" "$R/result.jsonl" "${from[@]}" --cpus "$allowed" 8>&- 9>&- || rc=$?
    trap '' TERM
    b="$(snap)"; kill "$mon" "$heat_watch" 2> /dev/null || true; wait "$mon" "$heat_watch" 2> /dev/null || true
    exec 8>&- || true
    heat >> "$R/heat.tsv" || :
    # a row that left memory was read from the disk inside a timed operation
    local left=0; warmth check "$span" > "$R/pool-end.txt" 2>&1 || left=1
    { echo "rows in memory at the end: $([ "$left" = 0 ] && echo yes || echo NO) ($(tail -n 1 "$R/pool-end.txt"))"
      echo "other cores busy during the run: mean $(other_cores "$a" "$b")"
      echo "driver exit $rc; memory.events: $(tr '\n' ' ' < "$cg/memory.events" 2> /dev/null)"; } >> "$R/env.txt"
    if [ "$(events oom)" -gt "$oom" ] && [ "$(events oom_kill)" -gt "$kills" ]; then echo "killed by the memory limit" > "$R/RAN"; fail "$l: killed by the memory limit: its own result, counted"; fi
    trap - TERM
    case "$rc" in 129 | 130 | 137 | 143) fail "$l: killed from outside: not counted, run it again" 4 ;; 2) fail "$l: the run could not start (arguments, files, or opening the adapter): not counted" 4 ;; esac
    if [ "$rc" != 0 ] && tail -c "+$((said + 1))" "$R/console.txt" | grep -E 'No space left on device|Disk quota exceeded|Input/output error' > /dev/null; then fail "$l: the disk failed: not counted, run it again" 4; fi
    if [ "$rc" != 0 ] || [ "$(wc -l < "$R/result.jsonl")" != 1 ]; then echo "program failed" > "$R/RAN"; fail "$l: no result row (exit $rc)"; fi
    ! deleted_back "$R/result.jsonl" || { echo "a deleted row came back" > "$R/RAN"; fail "$l: a deleted row came back"; }
    [ "$left" = 0 ] || fail "$l: rows left memory during the run: not counted, start keep-<size> and run it again" 4
    if [ -z "${KIT_ANY_HEAT:-}" ]; then
        local hot=0 said_heat; said_heat="$(uv run --no-project python -I -B "$HERE/heat.py" "$R/heat.tsv" "$R/result.jsonl")" || hot=$?
        echo "$said_heat" >> "$R/env.txt"
        [ "$hot" = 0 ] || fail "$l: $said_heat: not counted, run it again" 4
    fi
    echo "result" > "$R/RAN"
}

case "$OUT" in
    build)
        exec 9> "$WORK/build.lock"; flock -n 9 || refuse "another build is going"
        export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" JOBS="${JOBS:-4}"
        # the build files set the CPU level; flags of the calling shell would override them
        unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CFLAGS CXXFLAGS CPPFLAGS LDFLAGS ARCH MARCH
        # the Java libraries are built with this JDK (KIT_JDK, else JAVA_HOME)
        jdk="${KIT_JDK:-${JAVA_HOME:-}}"; [ -z "$jdk" ] || export JAVA_HOME="$jdk" JAVA_HOME_="$jdk" BK_JDK="$jdk" PATH="$jdk/bin:$PATH"
        if [ -z "${KIT_SRC:-}" ] && [ ! -d "$SRC" ]; then
            git clone -q "$REPO" "$BUILD/clone" 2>> "$R/console.txt" || [ -d "$BUILD/clone/.git" ] || refuse "cannot clone $REPO"
            git -C "$BUILD/clone" fetch -q origin "$COMMIT" || fail "commit $COMMIT is not in $REPO"
            rm -rf "${SRC:?}.new"; mkdir -p "$SRC.new"; git -C "$BUILD/clone" archive "$COMMIT" | tar -x -C "$SRC.new"; mv "$SRC.new" "$SRC"
        fi
        mkdir -p "$BUILD/target" "$BUILD/fake" "$BUILD/passed" "$WORK/third"; : > "$R/build.log"
        (cd "$SRC/driver" && cat src/truth.rs stream-common/src/{aging,data,filter,lib}.rs) | sha256sum | cut -c1-16 > "$BUILD/truth-key"
        # only its own libraries: another copy of the kit may have built others here
        for l in "${LIBS[@]}"; do rm -f "${BUILD:?}/passed/$l"; done
        (cd "$SRC/driver" && CARGO_TARGET_DIR="$BUILD/target/streaming-bench" cargo build --release --locked) >> "$R/build.log" 2>&1 || { tail -n 30 "$R/build.log"; fail "build of the driver"; }
        bad=(); built=(); : > "$R/cpu.txt"
        for l in "${LIBS[@]}"; do
            built+=("lib=$l:${ADAPTER[$l]}")
            a="${ADAPTER[$l]}"; dir="$SRC/adapters/$a"; so="$(so_of "$a")"
            # the conformance check runs with the adapter's defaults, or with adapters/<adapter>/conformance.json; a second line of the same adapter has
            # its own file, conformance-<line>.json, because it runs another index or another way to delete
            params='{}'; for f in "$dir/conformance.json" "$dir/conformance-$l.json"; do [ ! -f "$f" ] || params="$(cat "$f")"; done
            echo "== $l ($a)" >> "$R/build.log"
            if [ "$a" = fake ]; then
                cc -O2 -fPIC -shared "$SRC/driver/tests/fake_adapter.c" -o "$so" -lm >> "$R/build.log" 2>&1
            elif [ -f "$dir/Cargo.toml" ]; then
                (cd "$dir" && CARGO_TARGET_DIR="$BUILD/target/$a" cargo build --release --locked) >> "$R/build.log" 2>&1
            else
                # the library's sources are fetched at the commit of the adapter's PIN, under WORK/third
                # sources already under WORK/third are used where they are, also in a folder named <adapter>-<key>
                at="$WORK/third/$a"; [ -e "$at" ] || for d in "$at"-*; do [ ! -d "$d" ] || at="$d"; done
                (up="${a^^}"; up="${up//-/_}"; export "${up}_ROOT=$at" "${up}_DIR=$at"
                 { [ ! -f "$dir/fetch.sh" ] || bash "$dir/fetch.sh"; } &&
                     { [ ! -f "$dir/build-deps.sh" ] || bash "$dir/build-deps.sh"; } &&
                     make -C "$dir") >> "$R/build.log" 2>&1
            fi || { bad+=("$l"); echo "build of $l FAILED" | tee -a "$R/console.txt"; continue; }
            if [ "$a" = fake ]; then sha256sum < "$so" > "$BUILD/passed/$l"; continue; fi # the test adapter takes 8 dimensions only; the driver's tests cover it
            bash "$SRC/adapters/check-cpu.sh" "$D" "$so" >> "$R/cpu.txt" 2>&1 || { bad+=("$l"); echo "CPU level of $l REFUSED: it is not run" | tee -a "$R/console.txt"; continue; }
            "$D" conformance --adapter "$so" --work "$WORK/tmp" --params "$params" > "$R/conformance-$l.txt" 2>&1 || { bad+=("$l"); echo "conformance of $l FAILED: it is not run" | tee -a "$R/console.txt"; continue; }
            sha256sum < "$so" > "$BUILD/passed/$l"
        done
        uv run --no-project python -I -B "$HERE/machine.py" collect "$R/machine.json" "$SRC" "$WORK" "${built[@]}" >> "$R/console.txt" 2>&1 || fail "machine facts"
        [ "${#bad[@]}" = 0 ] || fail "not ready: ${bad[*]}" ;;
    data)
        uv run --no-project python -I -B "$HERE/data.py" --pool "$POOL_SOURCE" --queries "$QUERIES_SOURCE" --start "$NEW_START" --rows "$NEW_ROWS" \
            --scored "$SCORED_FIRST:$SCORED" --effort "$EFFORT_FIRST:$EFFORT" 2>&1 | tee -a "$R/console.txt" || fail data ;;
    truth-*)
        [ -x "$D" ] || refuse "run OUT=build first"
        size_vars "${OUT#truth-}"; mkdir -p "$TRUTHS"
        gen "$POOL_SOURCE" "$N" "$WRITE_OPS" write "$TRUTH_WRITE" --first-row "$NEW_START" "${RANGES[@]}" || fail "truth of the write stream"
        took="$(truth_rows "$TRUTH_WRITE")"; [ -n "$took" ] && [ "$took" -le "$NEW_ROWS" ] || { rm -f "${TRUTH_WRITE:?}" "${TRUTH_WRITE:?}.tune"; fail "the write stream takes ${took:-?} rows, NEW_ROWS is $NEW_ROWS"; }
        aging_pool "$POOL_SOURCE" "$N" "$AGING_OPS" "$SETTLE" "$AGING_POOL" --first-row "$NEW_START" || fail "aging pool"
        gen "$AGING_POOL" "$N" "$AGING_OPS" aging "$TRUTH_AGING" --settle-ops "$SETTLE" "${RANGES[@]}" || fail "truth of the aging stream" ;;
    keep-*)
        [ -x "$D" ] || refuse "run OUT=build first"
        size_vars "${OUT#keep-}"
        [ -s "$TRUTH_WRITE" ] && [ -s "$AGING_POOL" ] || refuse "run OUT=truth-${OUT#keep-} first"
        warmth keep "$KEEP_HOURS" "$POOL_SOURCE:$NEW_START:$(truth_rows "$TRUTH_WRITE")" "$AGING_POOL:0:all" 2>&1 | tee -a "$R/console.txt" || fail keep ;;
    smoke)
        [ -x "$D" ] || refuse "run OUT=build first"
        t="$WORK/tmp/smoke-write.bin"; p="$WORK/tmp/smoke-pool.bin"; ta="$WORK/tmp/smoke-aging.bin"
        rm -f "$t" "$p" "$ta"
        gen "$POOL_SOURCE" "$SMOKE_N" "$SMOKE_OPS" write "$t" --first-row "$SMOKE_START" "${RANGES[@]}" || fail "truth of the write stream"
        aging_pool "$POOL_SOURCE" "$SMOKE_N" "$SMOKE_AGING_OPS" "$SMOKE_SETTLE_OPS" "$p" --first-row "$SMOKE_START" || fail "aging pool"
        gen "$p" "$SMOKE_N" "$SMOKE_AGING_OPS" aging "$ta" --settle-ops "$SMOKE_SETTLE_OPS" "${RANGES[@]}" || fail "truth of the aging stream"
        bad=()
        for l in "${LIBS[@]}"; do
            filled "$l"
            out="$R/$l.jsonl"; rm -f "$out"
            passed "$l" || { bad+=("$l"); echo "smoke $l FAILED: build did not pass it" | tee -a "$R/console.txt"; continue; }
            if run_one "$l" "$SMOKE_RATE" write "$SMOKE_N" "$SMOKE_OPS" "$POOL_SOURCE" "$t" "$out" --first-row "$SMOKE_START" &&
                run_one "$l" "$SMOKE_RATE" aging "$SMOKE_N" "$SMOKE_AGING_OPS" "$p" "$ta" "$out" && [ "$(wc -l < "$out")" = 2 ] && ! deleted_back "$out"; then
                echo "smoke $l passed" | tee -a "$R/console.txt"
            else
                bad+=("$l"); echo "smoke $l FAILED" | tee -a "$R/console.txt"
            fi
        done
        [ "${#bad[@]}" = 0 ] || fail "smoke: ${bad[*]}" ;;
    order)
        uv run --no-project python -I -B "$HERE/order.py" --heavy "$HEAVY_1m" --cpu "$CLAIM_CPU" \
            --claims "100k-write:$MEM_100k_write:$CORE_write,100k-aging:$MEM_100k_aging:$CORE_aging,1m-write:$MEM_1m_write:$CORE_write,1m-aging:$MEM_1m_aging:$CORE_aging" \
            "${LIBS[@]}" | tee "$R/order.txt" ;;
    summary)
        uv run --no-project python -I -B "$HERE/summary.py" "$HERE/results" --settings "${KIT_SETTINGS:-$HERE/settings.tsv}" > "$R/tables.md" || fail summary
        cat "$R/tables.md" ;;
    *)
        [[ "$OUT" =~ ^([a-z0-9-]+)-(100k|1m)-(write|aging)-r[1-5]$ ]] || refuse "unknown label $OUT" 2
        l="${BASH_REMATCH[1]}"; size="${BASH_REMATCH[2]}"; mix="${BASH_REMATCH[3]}"
        [ -n "${ADAPTER[$l]:-}" ] || refuse "no library $l" 2
        filled "$l"
        [ -x "$D" ] && passed "$l" || refuse "$l is not built, or did not pass the CPU check or conformance: run OUT=build"
        size_vars "$size"
        if [ "$mix" = write ]; then truth="$TRUTH_WRITE"; pool="$POOL_SOURCE"; ops="$WRITE_OPS"; else truth="$TRUTH_AGING"; pool="$AGING_POOL"; ops="$AGING_OPS"; fi
        [ -s "$truth" ] && [ -s "$truth.tune" ] && [ -s "$pool" ] || refuse "run OUT=truth-$size first"
        if [ "$mix" = write ]; then span="$pool:$NEW_START:$(truth_rows "$truth")"; else span="$pool:0:all"; fi
        v="MEM_${size}_$mix"; c="CORE_$mix"
        claim "${!v}" "${!c}"
        warmth check "$span" >> "$R/console.txt" 2>&1 || refuse "the rows of this run are not in memory: run OUT=keep-$size beside the runs"
        line="$l $(params_of "$l") adapter ${ADAPTER[$l]} commit $COMMIT size $size n $N ops ${ops:-default} settle $SETTLE rate $RATE seed $SEED threads ${THREADS_OF[$l]} grid ${GRID_OF[$l]} core ${!c:-any} memory_gb ${!v} rows $NEW_START+$NEW_ROWS scored $SCORED_FIRST+$SCORED effort $EFFORT_FIRST+$EFFORT"
        timed "$line" "$l" "$mix" "$N" "$ops" "$pool" "$truth" "$span" ;;
esac
echo "KIT PASS $OUT" | tee -a "$R/console.txt"
