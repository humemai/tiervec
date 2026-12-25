#!/usr/bin/env bash
# Many small indexes on one machine (humemai/tiervec#752, #331): tiervec, FAISS, DiskANN3 (diskann3-store), Qdrant's index, VSAG, RaBitQ-Library,
# and an exact float32 scan. The Worker starts it as `bash ./run_ab.sh` with OUT=<label>:
#   build                         the driver and the exact scan at SHA; the final kit's adapters checked and their hashes written down (untimed)
#   data                          the vector files are there and large enough (untimed)
#   smoke                         every library of SMOKE_NAMES at a tiny size; fails when one scored nothing (untimed)
#   <name>-<test>-<p|e>-r<1..3>   one timed run on performance (p) or efficiency (e) cores
#   summary                       the tables (untimed)
# <name>: a setting of settings.tsv (8-bit ones), tiervec-<version of versions.tsv>, or exact. Any such name can be queued; the file copies are the
# final kit's. <test>: one1k, one10k (one index), n100, n1000 (that many indexes of ROWS_MANY rows in one process).
# Claims: cpu 2, one core type, no expect_cpu; memory_gb of config.env (MEM_<test>, or MEM_<test>_qdrant for a qdrant name).
# Results: results/$OUT/{result.jsonl, console.txt, env.txt, RAN}. Exit: 0 ran, 2 usage or SHA256SUMS, 3 the program failed, 4 precondition, 5 claim.
# A run that was stopped from outside writes no RAN: run the label again.
# shellcheck disable=SC2154
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9._-]{1,30}$ ]] || { echo "bad label $OUT" >&2; exit 2; }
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
RB="research/752-core-bakeoff/adapters"
ADAPTERS="${KIT_ADAPTERS:-$REUSE/adapters-$REUSE_SHA-$REUSE_SHA/src/$RB}"
VERSIONS_DIR="${KIT_VERSIONS:-$REUSE/driver-$REUSE_SHA/versions}"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
built() { [ -f "$SRC/BUILT" ] || fail "run OUT=build first" 4; }

# name -> SO and PARAMS
resolve() {
    local n="$1" lib params commit
    PARAMS='{}'
    case "$n" in
        exact) SO="$B/adapters/exact/build/libbk_exact.so"; return 0 ;;
        *1bit*) fail "$n has 1-bit codes: this test is 8-bit" 2 ;;
        tiervec-*)
            IFS=$'\t' read -r commit params < <(awk -F'\t' -v n="${n#tiervec-}" '$1 == n {print $2 "\t" $3}' versions.tsv) || fail "no version ${n#tiervec-} in versions.tsv" 2
            PARAMS="$params"; SO="$VERSIONS_DIR/$commit/$RB/tiervec/target/release/libbk_tiervec.so"; return 0 ;;
    esac
    IFS=$'\t' read -r lib params < <(awk -F'\t' -v n="$n" '$1 == n {print $2 "\t" $3}' settings.tsv) || fail "no setting $n in settings.tsv" 2
    PARAMS="$params"
    case "$lib" in
        diskann3) SO="$ADAPTERS/diskann3-store/target/release/libbk_diskann3_store.so" ;;
        qdrant) SO="$ADAPTERS/qdrant/target/release/libbk_qdrant.so" ;;
        faiss | vsag | rabitq) SO="$ADAPTERS/$lib/build/libbk_$lib.so" ;;
        *) fail "setting $n: unknown library $lib" 2 ;;
    esac
}
# the adapter is the one the build step saw
same_bytes() { # so
    [ -s "$1" ] || fail "no adapter $1" 4
    grep -qxF "$(sha256sum "$1")" "$SRC/programs.sha256" || fail "$1 is not the file that OUT=build recorded: run OUT=build again" 4
}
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
      grep -E 'MemTotal|MemAvailable' /proc/meminfo; df -h "$WORK" | tail -1; echo "open files limit $(ulimit -n) max_map_count $(cat /proc/sys/vm/max_map_count)"
      echo "KIT overrides: $(env | grep '^KIT_' | sort | tr '\n' ' ')"; } > "$R/env.txt"
}
env_end() { { echo "after: $(cat /proc/loadavg)"; grep -E '^(nr_throttled|throttled_usec) ' "$cg/cpu.stat" 2> /dev/null; tr '\n' ' ' < "$cg/memory.events" 2> /dev/null; echo; } >> "$R/env.txt" || true; }
# small <phase> <label> <work> <result> extra...
small() {
    local phase="$1" label="$2" w="$3" o="$4"; shift 4
    "$D" small "$phase" --adapter "$SO" --params "$PARAMS" --pool "$POOL" --queries "$QUERIES" --threads 2 --effort-grid "$EFFORT_GRID" \
        --target "$TARGET" --cpus "$allowed" --work "$w" --label "$label" --out "$o" "$@" >> "$R/console.txt" 2>&1
}
# many open files are a result to report, not a limit of the shell
ulimit -n "$(ulimit -Hn)"

case "$OUT" in
    build)
        exec 9> "$WORK/build.lock"; flock -n 9 || fail "another build is going" 4
        export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
        rm -f "$SRC/BUILT" # a build that fails leaves nothing that a run would take
        [[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || fail "SHA is 40 hex digits" 2
        [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC" || fail "cannot clone $REPO" 4
        git -C "$SRC" cat-file -e "$SHA^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$SHA" || fail "commit $SHA is not on $REPO" 4
        git -C "$SRC" checkout -q "$SHA" || fail "checkout"
        git -C "$SRC" cat-file -e "$REUSE_SHA^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$REUSE_SHA" || fail "commit $REUSE_SHA is not on $REPO" 4
        git -C "$SRC" diff --quiet "$REUSE_SHA" "$SHA" -- research/752-core-bakeoff/include || fail "the adapter interface differs from the reused adapters'" 4
        (cd "$B" && cargo build --release --locked) >> "$R/console.txt" 2>&1 || { tail -n 30 "$R/console.txt"; fail "build of the driver"; }
        make -B -C "$B/adapters/exact" >> "$R/console.txt" 2>&1 || { tail -n 30 "$R/console.txt"; fail "build of the exact scan"; }
        "$D" conformance --adapter "$B/adapters/exact/build/libbk_exact.so" --work "$WORK/tmp" > "$R/conformance-exact.txt" 2>&1 || fail "conformance of exact"
        rm -f "$SRC/programs.sha256.new"
        sos=()
        while IFS= read -r n; do
            resolve "$n"
            # a version or a library that the final kit has not built is left out, and its runs refuse
            [ -s "$SO" ] || { echo "not built by the final kit, left out: $n ($SO)" | tee -a "$R/console.txt"; continue; }
            sos+=("$SO")
        done < <(echo exact; awk -F'\t' '$1 !~ /^#/ && NF >= 3 && $1 !~ /1bit/ {print $1}' settings.tsv; awk -F'\t' '$1 !~ /^#/ && NF >= 3 {print "tiervec-" $1}' versions.tsv)
        mapfile -t sos < <(printf '%s\n' "${sos[@]}" | sort -u)
        sha256sum "${sos[@]}" > "$SRC/programs.sha256.new" && mv "$SRC/programs.sha256.new" "$SRC/programs.sha256"
        cp "$SRC/programs.sha256" "$R/programs.sha256"
        bash "$B/adapters/check-cpu.sh" "$D" "${sos[@]}" > "$R/cpu.txt" 2>&1 || { cat "$R/cpu.txt"; fail "not built at the common CPU level"; }
        : > "$SRC/BUILT" ;;
    data)
        built
        for f in "$POOL" "$QUERIES"; do [ -s "$f" ] || fail "no file $f" 4; done
        rows=$((($(stat -c %s "$POOL") - 8) / 3072))
        [ "$rows" -ge $((1000 * (ROWS_MANY + ADDS_n1000))) ] && [ "$rows" -ge $((100 * (ROWS_MANY + ADDS_n100))) ] || fail "$POOL has $rows rows, too few" 4
        echo "pool $POOL rows $rows; queries $QUERIES $((($(stat -c %s "$QUERIES") - 8) / 3072))" | tee -a "$R/console.txt" ;;
    smoke)
        built; : > "$R/result.jsonl"; bad=()
        for n in $SMOKE_NAMES; do
            resolve "$n"; same_bytes "$SO"
            w="$WORK/tmp/smoke-$n"; rm -rf "${w:?}"; mkdir -p "$w"
            small one "$n-one" "$w" "$R/result.jsonl" --rows "$SMOKE_ROWS" --reopens 3 --scored 100 --tune 50 || bad+=("$n-one")
            small prepare "$n-many" "$w" "$R/result.jsonl" --n "$SMOKE_N" --rows "$SMOKE_ROWS" --adds "$SMOKE_ADDS" || bad+=("$n-prepare")
            small open "$n-many" "$w" "$R/result.jsonl" --n "$SMOKE_N" --rows "$SMOKE_ROWS" --adds "$SMOKE_ADDS" || bad+=("$n-open")
            rm -rf "${w:?}"
        done
        [ "${#bad[@]}" = 0 ] || fail "smoke: ${bad[*]}"
        uv run --no-project python -I -B "$HERE/summary.py" --smoke "$R/result.jsonl" $SMOKE_NAMES | tee -a "$R/console.txt" || fail "smoke: rows were not scored" ;;
    summary)
        uv run --no-project python -I -B "$HERE/summary.py" "$HERE/results" > "$R/table.md" 2>> "$R/console.txt" || { tail -n 3 "$R/console.txt"; fail summary; }
        cat "$R/table.md" ;;
    *)
        [[ "$OUT" =~ ^(.+)-(one1k|one10k|n100|n1000)-([pe])-r[1-3]$ ]] || fail "unknown label $OUT" 2
        name="${BASH_REMATCH[1]}"; test="${BASH_REMATCH[2]}"; core="${BASH_REMATCH[3]}"
        built; resolve "$name"; same_bytes "$SO"
        mem="MEM_$test"; mem="${!mem}"
        if [[ "$name" == qdrant-* ]]; then q="MEM_${test}_qdrant"; mem="${!q:-$mem}"; fi
        claim "$core" "$mem"; env_start
        : > "$R/result.jsonl"; rc=0; lines=1
        w="$WORK/run/$OUT"; rm -rf "${w:?}"; mkdir -p "$w"
        said=$(stat -c %s "$R/console.txt" 2> /dev/null || echo 0) # this attempt's output starts here
        case "$test" in
            one1k | one10k)
                rows=1000; [ "$test" = one1k ] || rows=10000
                small one "$OUT" "$w" "$R/result.jsonl" --rows "$rows" --reopens "$REOPENS" || rc=$? ;;
            *)
                many="${test#n}"; adds="ADDS_$test"; lines=2
                # the driver stops opening indexes 2 GB below the claim, so that the number it reached is a result and not a kill
                small prepare "$OUT" "$w" "$R/result.jsonl" --n "$many" --rows "$ROWS_MANY" --adds "${!adds}" || rc=$?
                [ "$rc" != 0 ] || small open "$OUT" "$w" "$R/result.jsonl" --n "$many" --rows "$ROWS_MANY" --adds "${!adds}" --max-mem-gb $((mem > 3 ? mem - 2 : 1)) || rc=$? ;;
        esac
        rm -rf "${w:?}"; env_end
        oom="$(sed -n 's/^oom_kill //p' "$cg/memory.events" 2> /dev/null || true)"
        case "$rc" in 129 | 130 | 143) fail "killed from outside: not counted, run it again" 4 ;; 2) fail "the driver refused its arguments" 4 ;; esac
        [ "$rc" != 137 ] || [ "${oom:-0}" != 0 ] || fail "killed from outside: not counted, run it again" 4
        # the driver records a refused step and goes on, so a full or failing disk can be in the result of a run that exited 0
        disk='No space left on device|Disk quota exceeded|Input/output error'
        if grep -E "$disk" "$R/result.jsonl" > /dev/null || { [ "$rc" != 0 ] && grep -E "$disk" <(tail -c "+$((said + 1))" "$R/console.txt") > /dev/null; }; then
            fail "the disk failed, not the library: not counted, run it again" 4
        fi
        # a crash of the program is the result of that run: counted, named by the summary, not repeated
        [ "$rc" = 0 ] && [ "$(wc -l < "$R/result.jsonl")" = "$lines" ] || { echo "program failed (exit $rc)" > "$R/RAN"; fail "no result (exit $rc)"; }
        echo result > "$R/RAN" ;;
esac
