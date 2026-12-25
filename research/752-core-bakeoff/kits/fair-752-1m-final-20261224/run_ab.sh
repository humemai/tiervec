#!/usr/bin/env bash
# The last comparison of humemai/tiervec#752 at 1,000,000 vectors, on data no earlier run of the bake-off used. The Worker starts it as
# `bash ./run_ab.sh` with OUT=<label>.
#   build              tiervec's adapter for each line of versions.tsv, and the adapters of picked.tsv's libraries that changed (untimed)
#   data               the new pool file and query file, and the checks that no earlier run used them (untimed)
#   truth              the exact answers of the stream on the new files (untimed)
#   smoke              every name at 20,000 vectors, 2,000 operations: a row exists and no deleted row came back (untimed)
#   order              prints the labels of the 18 runs in their groups
#   <name>-r1..r5      one run of a version of versions.tsv or a library of picked.tsv (timed)
#   summary            every name side by side
# The first timed run writes down the NAMED version (results/NAMED); later runs and the summary refuse another mark.
# Each run may use 2 cores (a quota on performance cores, no core of its own). Nothing is refused for other programs: load.tsv keeps what ran
# beside it, env.txt the quota. A label that has a counted run (RAN) is never run again.
# Results: results/$OUT/{result.jsonl, console.txt, env.txt, load.tsv, LINE, RAN}. Exit: 0 ran, 2 usage, SHA256SUMS, or a bad list, 3 the
# program failed, 4 precondition (run it again), 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "bad label $OUT" >&2; exit 2; }
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
unset CARGO_TARGET_DIR
: "${WORK:?}" "${PROGRAMS:?}"
R="$HERE/results/$OUT"; mkdir -p "$R"
refuse() { echo "FINAL FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-4}"; }
fail() { refuse "$1" "${2:-3}"; }
mkdir -p "$WORK/tmp" "$WORK/data"
case "$(stat -f -c %T "$WORK")" in tmpfs | ramfs) refuse "WORK is in memory ($WORK): its files would count as memory of the runs" ;; esac
[ "$(realpath "$WORK")" != "$(realpath -m "$PROGRAMS")" ] || refuse "WORK is the work folder of the programs: that one is only read"
export TMPDIR="$WORK/tmp"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
SRC="$WORK/src"
LIBRARIES="faiss qdrant diskann3 vsag rabitq"

# --- the programs of the fair round (only read): its work folder, or (for a dry run) one folder with the driver and the five libraries ---
B="$PROGRAMS/tiervec/research/752-core-bakeoff"
if [ -d "$B" ]; then
    [ "$(cat "$PROGRAMS/BUILT" 2> /dev/null)" = "$FROZEN_SHA" ] || refuse "$PROGRAMS is not built at $FROZEN_SHA"
    D="$B/target/release/bakeoff"
    export FAISS_ROOT="$PROGRAMS/third/faiss" VSAG_ROOT="$PROGRAMS/third/vsag" RABITQ_ROOT="$PROGRAMS/third/rabitq"
else
    D="$PROGRAMS/bakeoff"
fi
[ -x "$D" ] || refuse "no driver at $D"
programs_so() { # library: the one that the fair round built
    [ -d "$B" ] || { echo "$PROGRAMS/libbk_$1.so"; return; }
    case "$1" in
        qdrant | diskann3) echo "$B/adapters/$1/target/release/libbk_$1.so" ;;
        *) echo "$B/adapters/$1/build/libbk_$1.so" ;;
    esac
}
tiervec_dir() { echo "$WORK/tiervec/$FROZEN_SHA/$1"; } # commit
tiervec_so() { echo "$(tiervec_dir "$1")/research/752-core-bakeoff/adapters/tiervec/target/release/libbk_tiervec.so"; }
ADAPTERS="$WORK/adapters/$FROZEN_SHA-$ADAPTERS_SHA"

# --- the names: versions.tsv (name, commit, params, NAMED on one line) and picked.tsv (library, params) ---
declare -A KIND=() COMMIT=() PARAMS=() LINE=()
VERSIONS=() PICKED=() NAMED=()
add_name() { # name kind params line
    [ -z "${KIND[$1]:-}" ] || refuse "$1 is listed twice" 2
    [[ "$3" == \{*\} ]] || refuse "$1: the params are one JSON object (one tab between the columns)" 2
    KIND[$1]="$2"; PARAMS[$1]="$3"; LINE[$1]="$4"
}
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in '' | '#'*) continue ;; esac
    [[ "$line" != *$'\t\t'* ]] || refuse "versions.tsv: one tab between the columns: $line" 2
    IFS=$'\t' read -r name commit params mark <<< "$line"
    [[ "$name" =~ ^[a-z0-9]+$ ]] && [[ " $LIBRARIES summary " != *" $name "* ]] || refuse "versions.tsv: bad name '$name'" 2
    [[ "$commit" =~ ^[0-9a-f]{40}$ ]] || refuse "versions.tsv: $name: the commit is 40 hex digits" 2
    case "$mark" in NAMED) NAMED+=("$name") ;; '') ;; *) refuse "versions.tsv: $name: the 4th column is NAMED or empty" 2 ;; esac
    add_name "$name" version "$params" "$name"$'\t'"$commit"$'\t'"$params"; COMMIT[$name]="$commit"; VERSIONS+=("$name")
done < versions.tsv
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in '' | '#'*) continue ;; esac
    IFS=$'\t' read -r name params <<< "$line"
    [[ " $LIBRARIES " == *" $name "* ]] || refuse "picked.tsv: unknown library '$name'" 2
    add_name "$name" library "$params" "$name"$'\t'"$params"; PICKED+=("$name")
done < picked.tsv
so_of() { # name
    if [ "${KIND[$1]}" = version ]; then tiervec_so "${COMMIT[$1]}"
    elif [ -f "$ADAPTERS/$1.path" ]; then cat "$ADAPTERS/$1.path"
    else echo "$ADAPTERS/not-built-$1"; fi
}
ready() { [ -s "$(so_of "$1")" ] || refuse "$1 is not built: run OUT=build"; }
one_named() {
    [ "${#NAMED[@]}" = 1 ] || refuse "versions.tsv: exactly one line is marked NAMED, found ${#NAMED[@]}" 2
    [ ! -f "$HERE/results/NAMED" ] || [ "$(cat "$HERE/results/NAMED")" = "${NAMED[0]}" ] ||
        refuse "the runs so far name $(cat "$HERE/results/NAMED"), versions.tsv marks ${NAMED[0]}: the mark does not move after a run" 2
}

POOL_NEW="$WORK/data/pool.bin"; QUERIES_NEW="$WORK/data/query.bin"
TRUTH="$WORK/truth-write-$N-$OPS-s$SEED.bin"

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

one() { # name n ops pool queries truth out extra... : one run
    local s="$1" n="$2" ops="$3" p="$4" qf="$5" t="$6" o="$7" w rc=0; shift 7
    w="$WORK/run/$OUT-$s"; rm -rf "${w:?}"; mkdir -p "$w"
    TMPDIR="$w" "$D" run --adapter "$(so_of "$s")" --pool "$p" --queries "$qf" --truth "$t" --n "$n" --ops "$ops" --seed "$SEED" --mix write --metric cos \
        --threads "$THREADS" --effort-grid "$EFFORT_GRID" --label "${LABEL:-$s}" --params "${PARAMS[$s]}" --work "$w" --out "$o" "$@" >> "$R/console.txt" 2>&1 || rc=3
    rm -rf "${w:?}"; return "$rc"
}

case "$OUT" in
    build)
        exec 9> "$WORK/build.lock"; flock -n 9 || refuse "another build is going"
        export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" JOBS="${JOBS:-4}"
        [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC" || refuse "cannot clone $REPO"
        git -C "$SRC" fetch -q origin || refuse "cannot fetch from $REPO"
        have() { git -C "$SRC" cat-file -e "$1^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$1" || fail "commit $1 is not on GitHub"; }
        crate() { (cd "$1" && cargo build --release --locked) >> "$R/build.log" 2>&1; } # from the crate's folder: its rust-toolchain.toml names the compiler
        conform() { # so, label
            "$D" conformance --adapter "$1" --work "$WORK/tmp" --params "$3" > "$R/conformance-$2.txt" 2>&1 || fail "conformance of $2"
        }
        unpack() { # folder commit:paths... : moved into place when complete
            local to="$1" x; shift
            [ -d "$to" ] && return 0
            rm -rf "${to:?}.new"; mkdir -p "$to.new"
            for x in "$@"; do
                have "${x%%:*}"; git -C "$SRC" archive "${x%%:*}" "${x#*:}" | tar -x -C "$to.new" || fail "sources ${x}"
            done
            mv "$to.new" "$to"
        }
        for s in "${VERSIONS[@]}"; do
            c="${COMMIT[$s]}"; [ ! -f "$(tiervec_dir "$c")/BUILT" ] || continue
            # the adapter of FROZEN_SHA beside rust/ of the version's commit
            unpack "$(tiervec_dir "$c")" "$c:rust" "$FROZEN_SHA:research/752-core-bakeoff/adapters" "$FROZEN_SHA:research/752-core-bakeoff/include"
            TIERVEC_COMMIT="$c" crate "$(tiervec_dir "$c")/research/752-core-bakeoff/adapters/tiervec" || { tail -n 30 "$R/build.log"; fail "build of $s ($c)"; }
            conform "$(tiervec_so "$c")" "$s" '{}'
            : > "$(tiervec_dir "$c")/BUILT"
        done
        mkdir -p "$ADAPTERS"
        for l in "${PICKED[@]}"; do
            [ ! -s "$ADAPTERS/$l.path" ] || continue
            have "$FROZEN_SHA"; have "$ADAPTERS_SHA"
            a=research/752-core-bakeoff/adapters; shared=(research/752-core-bakeoff/include "$a/common" "$a/rust-shim")
            if git -C "$SRC" diff --quiet "$FROZEN_SHA" "$ADAPTERS_SHA" -- "$a/$l" "${shared[@]}"; then
                so="$(programs_so "$l")"; echo "$l: unchanged since $FROZEN_SHA, the fair round's build" | tee -a "$R/console.txt"
            else
                [ "$l" != qdrant ] && [ "$l" != diskann3 ] && { [ -d "$B" ] || refuse "building $l needs the fair round's work folder"; }
                unpack "$ADAPTERS/src" "$ADAPTERS_SHA:research" "$ADAPTERS_SHA:rust"
                dir="$ADAPTERS/src/$a/$l"
                case "$l" in
                    qdrant | diskann3) crate "$dir" || { tail -n 30 "$R/build.log"; fail "build of $l"; }; so="$dir/target/release/libbk_$l.so" ;;
                    *)  # RaBitQ's Makefile builds its library under RABITQ_ROOT, which is in PROGRAMS: here it goes into the kit's own work folder
                        over=(); [ "$l" != rabitq ] || over=(BUILD="$ADAPTERS/rabitq-build")
                        make -C "$dir" "${over[@]}" >> "$R/build.log" 2>&1 || { tail -n 30 "$R/build.log"; fail "build of $l"; }; so="$dir/build/libbk_$l.so" ;;
                esac
                echo "$l: built at $ADAPTERS_SHA" | tee -a "$R/console.txt"
            fi
            params='{}'; [ "$l" != faiss ] || params='{"index":"hnswsq","rerank_k":2000}'
            conform "$so" "$l" "$params"
            echo "$so" > "$ADAPTERS/$l.path"
        done
        for s in "${VERSIONS[@]}" "${PICKED[@]}"; do echo "$s $(sha256sum < "$(so_of "$s")" | cut -c1-16) $(so_of "$s")"; done | tee -a "$R/console.txt" ;;
    data)
        [ ! -f "$HERE/results/NAMED" ] || refuse "runs exist: the data does not change under them"
        # answers and smoke passes of the files that were there before must not outlive them
        rm -f "${TRUTH:?}" "${HERE:?}/results/smoke/PASS"
        uv run --no-project python -I -B "$HERE/data.py" --pool "$POOL_SOURCE" --queries "$QUERIES_SOURCE" --start "$NEW_START" --rows "$((N + OPS))" \
            --used-rows "$USED_ROWS" --seed "$SEED" --out-pool "$POOL_NEW" --out-queries "$QUERIES_NEW" 2>&1 | tee -a "$R/console.txt" || fail data ;;
    truth)
        [ -s "$POOL_NEW" ] && [ -s "$QUERIES_NEW" ] || refuse "run OUT=data first"
        "$D" gen --pool "$POOL_NEW" --queries "$QUERIES_NEW" --n "$N" --ops "$OPS" --mix write --metric cos --seed "$SEED" --out "$TRUTH.tmp" >> "$R/console.txt" 2>&1 &&
            mv "$TRUTH.tmp" "$TRUTH" || fail truth
        sha256sum "$TRUTH" | tee -a "$R/console.txt" ;;
    smoke)
        rm -f "${R:?}/PASS"; : > "$R/result.jsonl"; t="$WORK/tmp/truth-smoke.bin"
        [ -s "$POOL_NEW" ] && [ -s "$QUERIES_NEW" ] || refuse "run OUT=data first"
        "$D" gen --pool "$POOL_NEW" --queries "$QUERIES_NEW" --n "$SMOKE_N" --ops "$SMOKE_OPS" --mix write --metric cos --seed "$SEED" --out "$t" >> "$R/console.txt" 2>&1 || fail truth
        all=("${VERSIONS[@]}" "${PICKED[@]}")
        [ "${#all[@]}" -gt 0 ] || refuse "versions.tsv and picked.tsv are empty"
        for s in "${all[@]}"; do
            ready "$s"; one "$s" "$SMOKE_N" "$SMOKE_OPS" "$POOL_NEW" "$QUERIES_NEW" "$t" "$R/result.jsonl" || fail "smoke $s"
            printf '%s' "${LINE[$s]}" > "$R/$s.line"
        done
        got=$(wc -l < "$R/result.jsonl"); [ "$got" = "${#all[@]}" ] || fail "smoke has $got rows of ${#all[@]}"
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || fail "a deleted row came back" ;;
    order)
        one_named; [ "${#VERSIONS[@]}" = 3 ] && [ "${#PICKED[@]}" = 3 ] || refuse "the order is for 3 versions and 3 libraries" 2
        # V1 is the NAMED version, V2 and V3 the other two as listed, L1 to L3 the libraries as listed. No two share more than two groups.
        declare -A at=([V1]="${NAMED[0]}" [L1]="${PICKED[0]}" [L2]="${PICKED[1]}" [L3]="${PICKED[2]}")
        i=2; for s in "${VERSIONS[@]}"; do [ "$s" = "${NAMED[0]}" ] || { at[V$i]="$s"; i=$((i + 1)); }; done
        declare -A seen=(); g=0
        for group in "V2 L2 V3 L1" "L3 L1 V1 L2" "L1 V2 V3 L3" "V1 L3 V3" "L2 V1 V2"; do
            g=$((g + 1)); line="group $g:"
            for x in $group; do s="${at[$x]}"; seen[$s]=$((${seen[$s]:-0} + 1)); line+=" $s-r${seen[$s]}"; done
            echo "$line"
        done | tee "$R/order.txt" ;;
    summary)
        one_named
        for s in "${VERSIONS[@]}" "${PICKED[@]}"; do printf '%s\t%s\t%s\n' "$s" "${KIND[$s]}" "${LINE[$s]}"; done > "$R/names.tsv"
        uv run --no-project python -I -B "$HERE/summary.py" "$HERE" "$R/names.tsv" "${NAMED[0]}" "$FROZEN_SHA" "$ADAPTERS_SHA" > "$R/table.md.tmp" &&
            mv "$R/table.md.tmp" "$R/table.md" || fail summary
        cat "$R/table.md" ;;
    *-r[1-5])
        s="${OUT%-r[1-5]}"; [ -n "${KIND[$s]:-}" ] || refuse "unknown label $OUT" 2
        one_named
        [ -f "$HERE/results/smoke/PASS" ] && [ "$(cat "$HERE/results/smoke/$s.line" 2> /dev/null)" = "${LINE[$s]}" ] || refuse "run OUT=smoke first: $s has not passed with this line"
        ready "$s"
        [ ! -f "$R/RAN" ] || refuse "$OUT has a counted run already"
        [ -s "$TRUTH" ] || refuse "no truth file: run OUT=truth"
        [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || refuse "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
        q="${HUMEM_HOST_CPU:-}"; [ "${q%.0}" = "$CLAIM_CPU" ] || refuse "the claim must be $CLAIM_CPU cpu, is ${HUMEM_HOST_CPU:-none}" 5
        if [ -z "${KIT_ANY_CPUS:-}" ]; then
            cpu_list() { echo "$1" | awk -F, '{for(i=1;i<=NF;i++){n=split($i,a,"-"); for(c=a[1];c<=a[n];c++) print c}}'; }
            [ -r /sys/devices/cpu_core/cpus ] || refuse "this host does not list its performance cores" 5
            stray="$(grep -vxFf <(cpu_list "$(cat /sys/devices/cpu_core/cpus)") <(cpu_list "$allowed") || true)"
            [ -z "$stray" ] || refuse "the claim is not on performance cores only: $allowed" 5
        fi
        exec 9> "$R/lock"; flock -n 9 || refuse "$OUT is running already"
        # whole or not at all: a run that starts beside this one must not read an empty mark
        [ -f "$HERE/results/NAMED" ] || { echo "${NAMED[0]}" > "$R/NAMED.tmp" && mv "$R/NAMED.tmp" "$HERE/results/NAMED"; }
        [ ! -f "$R/env.txt" ] || cat "$R/env.txt" >> "$R/attempts.log"
        { date -Is; hostname; echo "label $OUT driver $FROZEN_SHA adapters $ADAPTERS_SHA commit ${COMMIT[$s]:--} named ${NAMED[0]} quota $q cpus $allowed"
          echo "params ${PARAMS[$s]}"; echo "cpu.max $(cat "$cg/cpu.max" 2> /dev/null || echo unknown)"; cat /proc/loadavg
          grep -E 'MemTotal|MemAvailable' /proc/meminfo; sha256sum "$D" "$(so_of "$s")"; } > "$R/env.txt"
        printf '%s' "${LINE[$s]}" > "$R/LINE"; : > "$R/result.jsonl"; rc=0
        watch_load > "$R/load.tsv" 9>&- & mon=$!
        held() { echo "quota $1: $(grep -E '^(nr_periods|nr_throttled|throttled_usec) ' "$cg/cpu.stat" 2> /dev/null | tr '\n' ' ')" >> "$R/env.txt"; }
        held "before the run"; a="$(snap)"; LABEL="$OUT" one "$s" "$N" "$OPS" "$POOL_NEW" "$QUERIES_NEW" "$TRUTH" "$R/result.jsonl" --cpus "$allowed" 9>&- || rc=$?
        b="$(snap)"; held "after the run"; kill "$mon" 2> /dev/null || true; wait "$mon" 2> /dev/null || true
        echo "other cores during the run: mean $(other_cores "$a" "$b"), loadavg after $(cat /proc/loadavg)" >> "$R/env.txt"
        if [ "$rc" != 0 ] || [ "$(wc -l < "$R/result.jsonl")" != 1 ]; then echo "program failed" > "$R/RAN"; fail "$s: no result row (exit $rc)"; fi
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || { echo "a deleted row came back" > "$R/RAN"; fail "a deleted row came back"; }
        echo "result" > "$R/RAN" ;;
    *) echo "unknown OUT $OUT" >&2; exit 2 ;;
esac
[ "$OUT" != smoke ] || : > "$R/PASS"
echo "FINAL PASS $OUT" | tee -a "$R/console.txt"
