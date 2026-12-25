#!/usr/bin/env bash
# DiskANN3 with save and reopen (diskann3-store) against the plain adapter (diskann3), one commit, one setting (humemai/tiervec#752).
# The Worker starts it as `bash ./run_ab.sh` with OUT=<label>:
#   build                               the driver and both adapters at SHA, conformance, CPU level (untimed)
#   data                                the exact answers of the write and the aging stream (untimed)
#   smoke                               both adapters on a small write stream and a small aging stream (untimed)
#   <plain|store>-<write|aging>-<p|e>-r<1..3>   one timed run on performance (p) or efficiency (e) cores
#   open-1m                             build 1,000,000 rows, save, drop the file from the page cache, open, first search, compare (timed)
#   summary                             one table for each test and core type (untimed)
# Order: build, then data, then the runs; smoke after build (it needs no data); open-1m needs build only.
# Claims: cpu 2, one core type, no expect_cpu; memory_gb of config.env (5 for a run, 12 for open-1m).
# Results: results/$OUT/{result.jsonl, console.txt, env.txt, RAN}. Exit: 0 ran, 2 usage or SHA256SUMS, 3 the program failed, 4 precondition, 5 claim.
# A run that was stopped from outside writes no RAN: run the label again.
# shellcheck disable=SC2154
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "bad label $OUT" >&2; exit 2; }
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
unset CARGO_TARGET_DIR RUSTFLAGS
R="$HERE/results/$OUT"; mkdir -p "$R"
fail() { echo "KIT FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-3}"; }
mkdir -p "$WORK/tmp"
case "$(stat -f -c %T "$WORK")" in tmpfs | ramfs) fail "WORK is in memory ($WORK)" 4 ;; esac
export TMPDIR="$WORK/tmp"
SRC="$WORK/src-$SHA"
B="$SRC/research/752-core-bakeoff"
D="$B/target/release/bakeoff"
so() { case "$1" in plain) echo "$B/adapters/diskann3/target/release/libbk_diskann3.so" ;; store) echo "$B/adapters/diskann3-store/target/release/libbk_diskann3_store.so" ;; esac; }
# every value that shapes the exact answers is in the folder's name: a changed one makes new files
TRUTHS="$WORK/truth-$SHA-$N-$(echo "$POOL $QUERIES $SEED $WRITE_OPS $AGING_OPS $SETTLE ${RANGES[*]}" | sha256sum | cut -c1-8)"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
built() { [ -f "$SRC/BUILT" ] || fail "run OUT=build first" 4; }
claim() { # core(p|e) memory_gb : KIT_ANY=1 skips it (a rehearsal away from a Worker; its figures are not results)
    [ -z "${KIT_ANY:-}" ] || return 0
    local q="${HUMEM_HOST_CPU:-}" types=/sys/devices/cpu_core/cpus
    [ "${q%.0}" = 2 ] || fail "the claim must be 2 cpu, is ${q:-none}" 5
    awk '{exit !($1 != "max" && $1 == 2 * $2)}' "$cg/cpu.max" 2> /dev/null || fail "cpu.max is $(cat "$cg/cpu.max" 2> /dev/null || echo unknown), not a limit of 2 cpu" 5
    awk -v a="${HUMEM_HOST_MEMORY_GB:-0}" -v b="$2" 'BEGIN{exit !(a+0==b+0)}' || fail "the claim must have memory_gb $2, has ${HUMEM_HOST_MEMORY_GB:-none}" 5
    [ "$1" = p ] || types=/sys/devices/cpu_atom/cpus
    [ -r "$types" ] || fail "this host does not list its core types ($types)" 5
    cpu_list() { echo "$1" | awk -F, '{for(i=1;i<=NF;i++){n=split($i,a,"-"); for(c=a[1];c<=a[n];c++) print c}}'; }
    [ -z "$(grep -vxFf <(cpu_list "$(cat "$types")") <(cpu_list "$allowed") || true)" ] || fail "the claim has cpus of another core type than $1: $allowed" 5
}
env_start() {
    [ ! -f "$R/RAN" ] || fail "$OUT has a counted run already" 4
    exec 9> "$R/lock"; flock -n 9 || fail "$OUT is running already" 4
    { date -Is; hostname; echo "label $OUT sha $SHA quota ${HUMEM_HOST_CPU:-none} cpus $allowed memory_gb ${HUMEM_HOST_MEMORY_GB:-none}"; cat /proc/loadavg
      grep -E 'MemTotal|MemAvailable' /proc/meminfo; df -h "$WORK" | tail -1; echo "KIT overrides: $(env | grep '^KIT_' | sort | tr '\n' ' ')"; } > "$R/env.txt"
}
env_end() { { echo "after: $(cat /proc/loadavg)"; grep -E '^(nr_throttled|throttled_usec) ' "$cg/cpu.stat" 2> /dev/null; tr '\n' ' ' < "$cg/memory.events" 2> /dev/null; echo; } >> "$R/env.txt" || true; }
gen() { # pool n ops mix out extra...
    local p="$1" n="$2" ops="$3" mix="$4" o="$5"; shift 5
    [ -s "$o" ] && return 0
    "$D" gen --pool "$p" --queries "$QUERIES" --n "$n" ${ops:+--ops "$ops"} --mix "$mix" --metric cos --seed "$SEED" --out "$o.tmp" "${RANGES[@]}" "$@" >> "$R/console.txt" 2>&1 || return 1
    mv "$o.tmp.tune" "$o.tune" && mv "$o.tmp" "$o" # the tuning answers lie beside the truth file
}
aging_pool() { # n ops settle out
    [ -s "$4" ] && return 0
    "$D" aging-pool --pool "$POOL" --out "$4.tmp" --n "$1" --ops "$2" --seed "$SEED" --settle-ops "$3" >> "$R/console.txt" 2>&1 && mv "$4.tmp" "$4"
}
streams() { # folder n write_ops aging_ops settle
    mkdir -p "$1"
    gen "$POOL" "$2" "$3" write "$1/write.bin" || fail "truth of the write stream"
    aging_pool "$2" "$4" "$5" "$1/aging-pool.bin" || fail "aging pool"
    gen "$1/aging-pool.bin" "$2" "$4" aging "$1/aging.bin" --settle-ops "$5" || fail "truth of the aging stream"
}
drive() { # plain|store write|aging folder n write_ops aging_ops result label
    local w="$WORK/run/$OUT" p="$POOL" ops="$5" rc=0
    [ "$2" = write ] || { p="$3/aging-pool.bin"; ops="$6"; }
    rm -rf "${w:?}"; mkdir -p "$w"
    TMPDIR="$w" "$D" run --adapter "$(so "$1")" --pool "$p" --queries "$QUERIES" --truth "$3/$2.bin" --n "$4" ${ops:+--ops "$ops"} --seed "$SEED" --mix "$2" \
        --metric cos --threads 2 --effort-grid "$EFFORT_GRID" --label "$8" --params "$PARAMS" --work "$w" --out "$7" --cpus "$allowed" "${RANGES[@]}" >> "$R/console.txt" 2>&1 || rc=$?
    rm -rf "${w:?}"; return "$rc"
}
case "$OUT" in
    build)
        exec 9> "$WORK/build.lock"; flock -n 9 || fail "another build is going" 4
        export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
        [[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || fail "SHA is 40 hex digits" 2
        [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC" || fail "cannot clone $REPO" 4
        git -C "$SRC" cat-file -e "$SHA^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$SHA" || fail "commit $SHA is not on $REPO" 4
        git -C "$SRC" checkout -q "$SHA" || fail "checkout"
        for dir in "$B" "$B/adapters/diskann3" "$B/adapters/diskann3-store"; do
            (cd "$dir" && cargo build --release --locked) >> "$R/console.txt" 2>&1 || { tail -n 30 "$R/console.txt"; fail "build in $dir"; }
        done
        # both with their default params, as the clean kit does (the plain adapter's scalar form cannot add before a build, which two tests do); the
        # store adapter, whose codes are 8 bit either way, with the measured params too
        for a in plain store; do
            "$D" conformance --adapter "$(so "$a")" --work "$WORK/tmp" > "$R/conformance-$a.txt" 2>&1 || fail "conformance of $a"
        done
        "$D" conformance --adapter "$(so store)" --work "$WORK/tmp" --params "$PARAMS" > "$R/conformance-store-params.txt" 2>&1 || fail "conformance of store with PARAMS"
        bash "$B/adapters/check-cpu.sh" "$D" "$(so plain)" "$(so store)" > "$R/cpu.txt" 2>&1 || { cat "$R/cpu.txt"; fail "not built at the common CPU level"; }
        : > "$SRC/BUILT" ;;
    data)
        built; streams "$TRUTHS" "$N" "$WRITE_OPS" "$AGING_OPS" "$SETTLE" ;;
    smoke)
        built; t="$WORK/tmp/smoke"; rm -rf "${t:?}"
        streams "$t" "$SMOKE_N" "" "$SMOKE_AGING_OPS" "$SMOKE_SETTLE"
        : > "$R/result.jsonl"
        for a in plain store; do for mix in write aging; do
            drive "$a" "$mix" "$t" "$SMOKE_N" "" "$SMOKE_AGING_OPS" "$R/result.jsonl" "$a-$mix" || fail "smoke: $a $mix"
        done; done
        [ "$(wc -l < "$R/result.jsonl")" = 4 ] || fail "smoke: not four result rows"
        rm -rf "${t:?}" ;;
    open-1m)
        built; claim p "$MEM_open"; env_start
        uv run --no-project --with numpy python -c 'import numpy' >> "$R/console.txt" 2>&1 || fail "numpy" 4
        rm -rf "${WORK:?}/open"; mkdir -p "$WORK/open"
        uv run --no-project --with numpy python "$B/adapters/diskann3-store/roundtrip.py" "$(so store)" "$POOL" "$QUERIES" "$WORK/open" \
            --rows "$OPEN_ROWS" --changes 0 --no-log --drop-cache > "$R/result.jsonl" 2>> "$R/console.txt" || fail "open-1m: the program failed or an answer differed"
        rm -rf "${WORK:?}/open"; env_end; cat "$R/result.jsonl"; echo result > "$R/RAN" ;;
    summary)
        uv run --no-project python -I -B "$HERE/summary.py" "$HERE/results" > "$R/table.md" || fail summary
        cat "$R/table.md" ;;
    *)
        [[ "$OUT" =~ ^(plain|store)-(write|aging)-([pe])-r[1-3]$ ]] || fail "unknown label $OUT" 2
        a="${BASH_REMATCH[1]}"; mix="${BASH_REMATCH[2]}"; core="${BASH_REMATCH[3]}"
        built; [ -s "$TRUTHS/$mix.bin" ] || fail "run OUT=data first" 4
        claim "$core" "$MEM_run"; env_start
        : > "$R/result.jsonl"; rc=0
        said=$(stat -c %s "$R/console.txt" 2> /dev/null || echo 0) # this attempt's output starts here
        drive "$a" "$mix" "$TRUTHS" "$N" "$WRITE_OPS" "$AGING_OPS" "$R/result.jsonl" "$OUT" || rc=$?
        env_end
        case "$rc" in 129 | 130 | 137 | 143) fail "killed from outside: not counted, run it again" 4 ;; 2) fail "the driver refused its arguments" 4 ;; esac
        if [ "$rc" != 0 ] && tail -c "+$((said + 1))" "$R/console.txt" | grep -E 'No space left on device|Disk quota exceeded|Input/output error' > /dev/null; then
            fail "the disk failed, not the library: not counted, run it again" 4
        fi
        # a crash of the program is the result of that run: counted, named by the summary, not repeated
        [ "$rc" = 0 ] && [ "$(wc -l < "$R/result.jsonl")" = 1 ] || { echo "program failed" > "$R/RAN"; fail "no result row (exit $rc)"; }
        echo result > "$R/RAN" ;;
esac
