#!/usr/bin/env bash
# Old adapter against repaired adapter at 100,000 vectors (humemai/tiervec#752). The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
# One driver (FROZEN_SHA), one adapter build for each library and commit in arms.tsv.
#   build                       the driver, every arm's adapter, and its conformance at its params (untimed)
#   truth                       the exact answers of the write stream with seed 2 (untimed)
#   truth-aging                 the aging pool file and the exact answers of the aging stream with seed 2 (untimed)
#   smoke                       every arm on a small write stream (untimed)
#   <arm>-write-<c>-r1..r3      the write mix (timed), every arm but vsag. <c> is the core type of the claim: p (performance) or e (efficiency)
#   vsag-<old|new>-aging-<c>-r1..r3  the aging stream (timed)
#   summary                     each new arm beside its old arm on the same host and core type
# Runs may share the host: nothing is refused for other programs. load.tsv keeps what ran beside each run, env.txt the quota and the KIT_ overrides.
# A label that has a counted run (RAN) is never run again.
# Results: results/$OUT/{result.jsonl, console.txt, env.txt, load.tsv, ARM, HOST, RAN}. Exit: 0 ran, 2 usage or SHA256SUMS, 3 the program failed,
# 4 precondition (run it again), 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "bad label $OUT" >&2; exit 2; }
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
unset CARGO_TARGET_DIR
: "${WORK:?}"
R="$HERE/results/$OUT"; mkdir -p "$R"
refuse() { echo "FIX FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-4}"; }
fail() { refuse "$1" "${2:-3}"; }
mkdir -p "$WORK/tmp"
case "$(stat -f -c %T "$WORK")" in tmpfs | ramfs) refuse "WORK is in memory ($WORK): its files would count as memory of the runs" ;; esac
export TMPDIR="$WORK/tmp"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
SRC="$WORK/src"; FROZEN="$WORK/frozen/research/752-core-bakeoff"; D="$FROZEN/target/release/bakeoff"
ARM_DIR() { echo "$WORK/arms/${COMMIT[$1]}/research/752-core-bakeoff/adapters/${LIB[$1]}"; } # arm
so_of() { case "${LIB[$1]}" in qdrant) echo "$(ARM_DIR "$1")/target/release/libbk_qdrant.so" ;; *) echo "$(ARM_DIR "$1")/build/libbk_${LIB[$1]}.so" ;; esac; } # arm

# --- arms.tsv: name, library, commit, params ---
declare -A LIB=() COMMIT=() PARAMS=() LINE=()
ARMS=()
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in '' | '#'*) continue ;; esac
    IFS=$'\t' read -r name lib commit params <<< "$line"
    [[ "$name" =~ ^(faiss|rabitq|qdrant|vsag)-(old|new|tq)$ ]] || refuse "arms.tsv: bad arm name '$name'" 2
    [[ "$lib" =~ ^(faiss|rabitq|qdrant|vsag)$ && "$commit" =~ ^[0-9a-f]{40}$ && "$params" == \{*\} ]] || refuse "arms.tsv: bad line of $name" 2
    ARMS+=("$name"); LIB[$name]="$lib"; COMMIT[$name]="$commit"; PARAMS[$name]="$params"; LINE[$name]="$line"
done < arms.tsv
built() { [ -f "$WORK/built/$1" ] && [ "$(cat "$WORK/built/$1")" = "${LINE[$1]}" ] && [ -x "$D" ] && [ -s "$(so_of "$1")" ]; } # arm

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

truth_file() { echo "$WORK/truth-write-$N-$WRITE_OPS-s$SEED.bin"; }
pool_aging() { echo "$WORK/aging-pool-$N-$AGING_OPS-s$SEED.bin"; }
truth_aging() { echo "$WORK/truth-aging-$N-$AGING_OPS-s$SEED.bin"; }
one() { # arm mix pool n ops truth out extra... : one run of an arm
    local arm="$1" mix="$2" p="$3" n="$4" ops="$5" t="$6" o="$7" w rc=0; shift 7
    w="$WORK/run/$OUT-$arm"; rm -rf "${w:?}"; mkdir -p "$w"
    TMPDIR="$w" "$D" run --adapter "$(so_of "$arm")" --pool "$p" --queries "$QUERIES" --truth "$t" --n "$n" --ops "$ops" --seed "$SEED" --mix "$mix" \
        --metric cos --threads "$THREADS" --effort-grid "$EFFORT_GRID" --label "${LABEL:-$arm}" --params "${PARAMS[$arm]}" --work "$w" --out "$o" "$@" \
        >> "$R/console.txt" 2>&1 || rc=3
    rm -rf "${w:?}"; return "$rc"
}
gen() { # n ops out
    "$D" gen --pool "$POOL" --queries "$QUERIES" --n "$1" --ops "$2" --mix write --metric cos --seed "$SEED" --out "$3.tmp" >> "$R/console.txt" 2>&1 && mv "$3.tmp" "$3"
}

case "$OUT" in
    build)
        exec 9> "$WORK/build.lock"; flock -n 9 || refuse "another build is going"
        export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
        [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC"
        git -C "$SRC" fetch -q origin
        crate() { (cd "$1" && cargo build --release --locked) >> "$R/build.log" 2>&1; } # from the crate's folder: its rust-toolchain.toml names the compiler
        have() { git -C "$SRC" cat-file -e "$1^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$1" || fail "commit $1 is not on GitHub"; }
        sources() { # commit folder paths...: unpacked under another name first
            local c="$1" to="$2"; shift 2; [ ! -d "$to" ] || return 0
            have "$c"; rm -rf "${to:?}.new"; mkdir -p "$to.new"; git -C "$SRC" archive "$c" "$@" | tar -x -C "$to.new" && mv "$to.new" "$to" || fail "sources of $c"
        }
        sources "$FROZEN_SHA" "$WORK/frozen" research
        crate "$FROZEN" || { tail -n 30 "$R/build.log"; fail "build of the driver"; }
        # the library is built from a copy of the sources, on this host (-march=native)
        if [ ! -f "$WORK/third/rabitq/COPIED" ]; then
            [ -f "$RABITQ_SRC/CMakeLists.txt" ] || refuse "no RaBitQ-Library sources in $RABITQ_SRC"
            rm -rf "${WORK:?}/third/rabitq"; mkdir -p "$WORK/third/rabitq"
            cp -a "$RABITQ_SRC" "$WORK/third/rabitq/src" && : > "$WORK/third/rabitq/COPIED" || fail "copy of the RaBitQ-Library sources"
        fi
        for arm in "${ARMS[@]}"; do
            ! built "$arm" || continue
            c="${COMMIT[$arm]}"; sources "$c" "$WORK/arms/$c" research/752-core-bakeoff/adapters research/752-core-bakeoff/include
            case "${LIB[$arm]}" in
                qdrant) crate "$(ARM_DIR "$arm")" ;;
                faiss) make -B -C "$(ARM_DIR "$arm")" FAISS_ROOT="$FAISS_TREE" >> "$R/build.log" 2>&1 ;;
                rabitq) make -C "$(ARM_DIR "$arm")" RABITQ_ROOT="$WORK/third/rabitq" >> "$R/build.log" 2>&1 ;;
                vsag) make -B -C "$(ARM_DIR "$arm")" VSAG_ROOT="$VSAG_TREE" >> "$R/build.log" 2>&1 ;;
            esac || { tail -n 30 "$R/build.log"; fail "build of $arm"; }
            "$D" conformance --adapter "$(so_of "$arm")" --work "$WORK/tmp" --params "${PARAMS[$arm]}" > "$R/conformance-$arm.txt" 2>&1 || fail "conformance of $arm"
            mkdir -p "$WORK/built"; printf '%s' "${LINE[$arm]}" > "$WORK/built/$arm"
        done
        for arm in "${ARMS[@]}"; do echo "$arm $(sha256sum < "$(so_of "$arm")" | cut -c1-16) ${COMMIT[$arm]}"; done | tee -a "$R/console.txt" ;;
    truth)
        [ -x "$D" ] || refuse "run OUT=build first"
        t="$(truth_file)"; [ -s "$t" ] || gen "$N" "$WRITE_OPS" "$t" || fail "truth of the write stream" ;;
    truth-aging)
        [ -x "$D" ] || refuse "run OUT=build first"
        p="$(pool_aging)"; t="$(truth_aging)"
        if [ ! -s "$p" ]; then
            "$D" aging-pool --pool "$POOL" --out "$p.tmp" --n "$N" --ops "$AGING_OPS" --seed "$SEED" --settle-ops "$AGING_SETTLE_OPS" >> "$R/console.txt" 2>&1 && mv "$p.tmp" "$p" || fail "aging pool"
        fi
        if [ ! -s "$t" ]; then
            "$D" gen --pool "$p" --queries "$QUERIES" --n "$N" --ops "$AGING_OPS" --mix aging --metric cos --seed "$SEED" --settle-ops "$AGING_SETTLE_OPS" --out "$t.tmp" >> "$R/console.txt" 2>&1 && mv "$t.tmp" "$t" || fail "truth of the aging stream"
        fi ;;
    smoke)
        [ -x "$D" ] || refuse "run OUT=build first"
        rm -f "$R/PASS"; t="$WORK/tmp/truth-smoke.bin"
        gen "$SMOKE_N" "$SMOKE_OPS" "$t" || fail truth
        for arm in "${ARMS[@]}"; do
            built "$arm" || refuse "$arm is not built: run OUT=build"
            rm -f "${R:?}/${arm:?}.jsonl"
            one "$arm" write "$POOL" "$SMOKE_N" "$SMOKE_OPS" "$t" "$R/$arm.jsonl" || fail "smoke $arm"
            [ "$(wc -l < "$R/$arm.jsonl")" = 1 ] || fail "smoke $arm: no result row"
            ! grep -q '"violations_deleted_returned":[1-9]' "$R/$arm.jsonl" || fail "smoke $arm: a deleted row came back"
        done
        cat arms.tsv > "$R/PASS" ;;
    summary)
        uv run --no-project python -I -B "$HERE/summary.py" "$HERE" > "$R/table.md.tmp" && mv "$R/table.md.tmp" "$R/table.md" || fail summary
        cat "$R/table.md" ;;
    *)
        [[ "$OUT" =~ ^((faiss|rabitq|qdrant)-(old|new|tq)-write|vsag-(old|new)-aging)-([pe])-r[1-3]$ ]] || refuse "unknown label $OUT" 2
        arm="${BASH_REMATCH[1]%-*}"; mix="${BASH_REMATCH[1]##*-}"; core="${BASH_REMATCH[5]}"
        [ -n "${COMMIT[$arm]:-}" ] || refuse "no arm $arm in arms.tsv" 2
        c="${COMMIT[$arm]}"; built "$arm" || refuse "$arm is not built: run OUT=build"
        cmp -s arms.tsv "$HERE/results/smoke/PASS" || refuse "run OUT=smoke first: it has not passed"
        [ ! -f "$R/RAN" ] || refuse "$OUT has a counted run already"
        extra=()
        if [ "$mix" = write ]; then
            p="$POOL"; t="$(truth_file)"; ops="$WRITE_OPS"
        else
            p="$(pool_aging)"; t="$(truth_aging)"; ops="$AGING_OPS"; extra=(--settle-ops "$AGING_SETTLE_OPS")
        fi
        [ -s "$t" ] && [ -s "$p" ] || refuse "no truth file: run OUT=truth or OUT=truth-aging"
        [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || refuse "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
        q="${HUMEM_HOST_CPU:-}"; [ "${q%.0}" = "$CLAIM_CPU" ] || refuse "the claim must be $CLAIM_CPU cpu, is ${HUMEM_HOST_CPU:-none}" 5
        # the claim's cpus must all be of the core type that the label names (Linux lists them for hybrid processors)
        type_file=/sys/devices/cpu_core/cpus; [ "$core" = p ] || type_file=/sys/devices/cpu_atom/cpus
        if [ -z "${KIT_ANY_CPUS:-}" ]; then
            [ -r "$type_file" ] || refuse "this host does not list its core types ($type_file)" 5
            cpu_list() { echo "$1" | awk -F, '{for(i=1;i<=NF;i++){n=split($i,a,"-"); for(c=a[1];c<=a[n];c++) print c}}'; }
            stray="$(grep -vxFf <(cpu_list "$(cat "$type_file")") <(cpu_list "$allowed") || true)"
            [ -z "$stray" ] || refuse "the label says core type $core, the claim has other cpus: $allowed" 5
        fi
        exec 9> "$R/lock"; flock -n 9 || refuse "$OUT is running already"
        [ ! -f "$R/env.txt" ] || cat "$R/env.txt" >> "$R/attempts.log"
        { date -Is; hostname; echo "label $OUT commit $c quota $q core type $core cpus $allowed"; echo "params ${PARAMS[$arm]}"; echo "KIT overrides: $(env | grep '^KIT_' | sort | tr '\n' ' ')"; echo "cpu.max $(cat "$cg/cpu.max" 2> /dev/null || echo unknown)"
          cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; sha256sum "$D" "$(so_of "$arm")"; } > "$R/env.txt"
        printf '%s' "${LINE[$arm]}" > "$R/ARM"; echo "$HOST_LABEL" > "$R/HOST"; : > "$R/result.jsonl"; rc=0
        watch_load > "$R/load.tsv" 9>&- & mon=$!
        held() { echo "quota $1: $(grep -E '^(nr_periods|nr_throttled|throttled_usec) ' "$cg/cpu.stat" 2> /dev/null | tr '\n' ' ')" >> "$R/env.txt"; }
        held "before the run"; a="$(snap)"; LABEL="$OUT" one "$arm" "$mix" "$p" "$N" "$ops" "$t" "$R/result.jsonl" "${extra[@]}" --cpus "$allowed" 9>&- || rc=$?
        b="$(snap)"; held "after the run"; kill "$mon" 2> /dev/null || true; wait "$mon" 2> /dev/null || true
        echo "other cores during the run: mean $(other_cores "$a" "$b"), loadavg after $(cat /proc/loadavg)" >> "$R/env.txt"
        if [ "$rc" != 0 ] || [ "$(wc -l < "$R/result.jsonl")" != 1 ]; then echo "program failed" > "$R/RAN"; fail "$arm: no result row (exit $rc)"; fi
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || { echo "a deleted row came back" > "$R/RAN"; fail "a deleted row came back"; }
        echo "result" > "$R/RAN" ;;
esac
echo "FIX PASS $OUT" | tee -a "$R/console.txt"
