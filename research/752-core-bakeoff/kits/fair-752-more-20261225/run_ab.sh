#!/usr/bin/env bash
# Started by the Worker as `bash ./run_ab.sh` with OUT=<label> (humemai/tiervec#752):
#   build-<lib>   one of the older adapters: library sources, adapter, CPU check, conformance
#   truth         the exact answers of the short aging stream and of the smoke stream
#   smoke-<lib>   10,000 rows of the write stream
#   check-<lib>   100,000 rows, write stream, seed 2, development rows, settings.tsv's one line
#   aging-<lib>   the same rows, short aging stream
# Results: results/$OUT/. Nothing under $OLD is written.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
unset CARGO_TARGET_DIR
R="$HERE/results/$OUT"; mkdir -p "$R" "$WORK/tmp" "$WORK/so" "$WORK/truth" "$WORK/run"
export TMPDIR="$WORK/tmp"
fail() { echo "FAIL $1" | tee -a "$R/console.txt" >&2; exit 3; }
D="$OLD/driver-$DRIVER_SHA/frozen/research/752-core-bakeoff/target/release/bakeoff"
FIVE="$OLD/adapters-$DRIVER_SHA-$DRIVER_SHA/src/research/752-core-bakeoff/adapters"
RANGES=(--first-scored-query 2000 --scored-queries 1000 --first-tune-query 4000 --tune-queries 1000)
AGING_POOL="$WORK/truth/aging-pool-$N-$AGING_OPS-s$SEED.bin"
TRUTH_AGING="$WORK/truth/truth-aging-$N-$AGING_OPS-s$SEED.bin"
TRUTH_SMOKE="$WORK/truth/truth-smoke-$SMOKE_N-s$SEED.bin"
[ -x "$D" ] || fail "no driver $D"
start=$(date +%s)

so_of() {
    case "$1" in
        faiss | vsag | rabitq) echo "$FIVE/$1/build/libbk_$1.so" ;;
        qdrant) echo "$FIVE/qdrant/target/release/libbk_qdrant.so" ;;
        diskann3) echo "$FIVE/diskann3-store/target/release/libbk_diskann3_store.so" ;;
        *) cat "$WORK/so/$1" 2> /dev/null || echo "$WORK/so/$1-not-built" ;;
    esac
}
# a name is a library, or <library>.<variant> for a step of the fallback (its own line of settings.tsv)
params_of() { awk -F'\t' -v l="$1" '$1 == l {print $2}' settings.tsv; }
grid_of() { local v="GRID_${1//-/_}"; echo "${!v:-$EFFORT_GRID}"; }

build() { # library
    local l="$1" src a dir so ad="$1"
    [ "$l" != faiss-flat ] || ad=faiss
    [ -d "$WORK/src-$l/.git" ] || git clone -q --no-checkout "$REPO" "$WORK/src-$l"
    git -C "$WORK/src-$l" fetch -q origin research/older-adapters-752
    src="$WORK/build/$l-${ADAPTERS_SHA:0:12}"; a=research/752-core-bakeoff
    rm -rf "${src:?}"; mkdir -p "$src"
    git -C "$WORK/src-$l" archive "$ADAPTERS_SHA" "$a/adapters" "$a/include" | tar -x -C "$src"
    dir="$src/$a/adapters/$ad"
    export JOBS=4 CARGO_BUILD_JOBS=4 BK_JDK="$JDK"
    export HNSWLIB_DIR="$WORK/third/hnswlib" USEARCH_DIR="$WORK/third/usearch" NGT_ROOT="$WORK/third/ngt" SCANN_ROOT="$WORK/third/scann"
    export ZVEC_ROOT="$WORK/third/zvec" SVS_ROOT="$WORK/third/svs" LUCENE_DIR="$WORK/third/lucene" JVECTOR_DIR="$WORK/third/jvector"
    case "$l" in
        faiss-flat) # the FAISS and OpenBLAS that the final kit built are read where they are
            make -B -C "$dir" FAISS_ROOT="$(echo "$OLD"/third/faiss-415202ec*)" >> "$R/build.log" 2>&1 || return 1; so="$dir/build/libbk_faiss.so" ;;
        lance) (cd "$dir" && cargo build --release --locked) >> "$R/build.log" 2>&1 || return 1; so="$dir/target/release/libbk_lance.so" ;;
        *)
            {
                bash "$dir/fetch.sh" && { [ ! -f "$dir/build-deps.sh" ] || bash "$dir/build-deps.sh"; } &&
                    case "$l" in
                        lucene | jvector) make -B -C "$dir" JAVA_HOME_="$JDK" ;;
                        scann) make -C "$dir" ;;
                        *) make -B -C "$dir" ;;
                    esac
            } >> "$R/build.log" 2>&1 || return 1
            so="$dir/build/libbk_$l.so"
            [ "$l" != svs ] || so="$dir/build/libbk_svs_plain.so" ;; # 8-bit codes are in the plain index only
    esac
    echo "$so" > "$WORK/so/$l"
    "$D" caps --adapter "$so" > "$R/caps.json" 2>> "$R/build.log" || return 1
    bash "$src/$a/adapters/check-cpu.sh" "$D" "$so" 2>&1 | tee -a "$R/console.txt" || return 1
    "$D" conformance --adapter "$so" --work "$WORK/tmp" --params '{}' > "$R/conformance.txt" 2>&1 || return 2
}

one_run() { # library mix n ops pool truth
    local l="$1" mix="$2" n="$3" ops="$4" pool="$5" truth="$6" w="$WORK/run/$OUT" so rc=0
    so="$(so_of "${l%%.*}")"; [ -s "$so" ] || fail "$l is not built: $so"
    [ -s "$truth" ] && [ -s "$truth.tune" ] || fail "no truth $truth"
    rm -rf "${w:?}" "$R/result.jsonl"; mkdir -p "$w"
    echo "$l $(params_of "$l") adapter $(sha256sum < "$so" | cut -c1-16) cpus ${HUMEM_HOST_CPUS:-} $(date -Is)" > "$R/env.txt"
    TMPDIR="$w" "$D" run --adapter "$so" --pool "$pool" --queries "$QUERIES" --truth "$truth" --n "$n" ${ops:+--ops "$ops"} --seed "$SEED" --mix "$mix" --metric cos \
        --threads "$THREADS" --effort-grid "$(grid_of "${l%%.*}")" --label "$l" --params "$(params_of "$l")" --work "$w" --out "$R/result.jsonl" "${RANGES[@]}" >> "$R/console.txt" 2>&1 || rc=$?
    rm -rf "${w:?}"
    echo "memory_peak $(cat "/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)/memory.peak" 2> /dev/null || echo unknown)" >> "$R/env.txt"
    return "$rc"
}

rc=0
case "$OUT" in
    build-*) build "${OUT#build-}" || { rc=$?; tail -n 40 "$R/build.log"; tail -n 30 "$R/conformance.txt" 2> /dev/null || true; } ;;
    truth)
        [ -s "$AGING_POOL" ] || { "$D" aging-pool --pool "$POOL" --out "$AGING_POOL.tmp" --n "$N" --ops "$AGING_OPS" --seed "$SEED" --settle-ops "$SETTLE" >> "$R/console.txt" 2>&1 && mv "$AGING_POOL.tmp" "$AGING_POOL"; }
        gen() { # pool n ops mix out extra...
            local p="$1" n="$2" ops="$3" mix="$4" o="$5"; shift 5
            [ -s "$o" ] && return 0
            "$D" gen --pool "$p" --queries "$QUERIES" --n "$n" ${ops:+--ops "$ops"} --mix "$mix" --metric cos --seed "$SEED" --out "$o.tmp" "${RANGES[@]}" "$@" >> "$R/console.txt" 2>&1 && mv "$o.tmp.tune" "$o.tune" && mv "$o.tmp" "$o"
        }
        gen "$AGING_POOL" "$N" "$AGING_OPS" aging "$TRUTH_AGING" --settle-ops "$SETTLE"
        gen "$POOL" "$SMOKE_N" "" write "$TRUTH_SMOKE" ;;
    smoke-*) one_run "${OUT#smoke-}" write "$SMOKE_N" "" "$POOL" "$TRUTH_SMOKE" || rc=$? ;;
    check-*) one_run "${OUT#check-}" write "$N" "" "$POOL" "$TRUTH_DEV_WRITE" || rc=$? ;;
    aging-*) one_run "${OUT#aging-}" aging "$N" "$AGING_OPS" "$AGING_POOL" "$TRUTH_AGING" || rc=$? ;;
    *) echo "unknown label $OUT" >&2; exit 2 ;;
esac
echo "seconds $(($(date +%s) - start)) exit $rc" | tee -a "$R/env.txt"
exit "$rc"
